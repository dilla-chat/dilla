//! Task 10: Notifications and Voice & audio on the redesign's row family. Their choices save at once; each row says
//! "Saved" or that the control is back (`settings_status`). "Call sounds" and "Ring for calls" moved from Notifications to
//! Voice & audio on the same stored keys. Neither section is drawn with a client here: the sounds are kept in the section's
//! own preferences, written under the keys and values the client writes.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::features::notify::{KEY_SOUND_RING, KEY_SOUND_VOICE, NotifyMode};
use dilla_client::features::voice_prefs::{InputMode, Setting};
use dilla_client::state::{AppState, Community, CommunityId, UserId};
use dilla_desktop::router::UserSection;
use dilla_desktop::screens::notify::{self, Actions, Change, Statuses};
use dilla_desktop::screens::voice_settings::section::{RowChange, VoiceSection};
use dilla_desktop::screens::voice_settings::section_view;
use dilla_desktop::slots::{SectionId, SlotCx};
use dilla_desktop_ui::components::settings::row::RowStatus;
use gpui::{
    Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div,
};

use crate::support::{centre_of, click_node, says, tree_now};

const FIRST: CommunityId = CommunityId([1; 16]);
const SECOND: CommunityId = CommunityId([2; 16]);

fn two_servers() -> AppState {
    let community = |id: CommunityId, name: &str| Community {
        id,
        name: name.into(),
        owner: UserId([9; 16]),
        policy_version: 0,
    };
    AppState {
        communities: vec![
            community(FIRST, "Midgard Crew"),
            community(SECOND, "Northern Lights"),
        ],
        ..AppState::default()
    }
}

#[derive(Clone, Copy, Debug)]
enum Which {
    Notifications,
    Voice,
}

/// One section in a window with the shared focus keys, with no client.
struct Host {
    root: FocusHandle,
    which: Which,
    ctx: SlotCx,
    voice: Option<Entity<VoiceSection>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = match self.which {
            Which::Notifications => notify::settings_section(
                SectionId::User(UserSection::Notifications),
                &self.ctx,
                window,
                cx,
            ),
            Which::Voice => {
                let view = section_view(&self.ctx, window, cx);
                self.voice = Some(view.clone());
                view.into_any_element()
            }
        };
        div()
            .id("host")
            .track_focus(&self.root)
            .size_full()
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &dilla_desktop::screens::FocusPrevious, window, cx| {
                window.focus_prev(cx)
            })
            .child(section)
    }
}

fn open(
    cx: &mut TestAppContext,
    which: Which,
    state: AppState,
) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (host, cx) = cx.add_window_view(|_, cx| Host {
        root: cx.focus_handle(),
        which,
        ctx: SlotCx {
            state: Arc::new(state),
            ..SlotCx::default()
        },
        voice: None,
    });
    cx.simulate_resize(gpui::size(gpui::px(960.0), gpui::px(3200.0)));
    cx.run_until_parked();
    (host, cx)
}

fn voice_section(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<VoiceSection> {
    host.read_with(cx, |h, _| {
        h.voice.clone().expect("the voice section is drawn")
    })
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

/// Whether the radio button `name` is the checked one of its group.
fn radio_checked(cx: &mut VisualTestContext, name: &str) -> bool {
    let _ = tree_now(cx);
    cx.update(|window, _| {
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == gpui::accesskit::Role::RadioButton && n.label() == Some(name)
            })
            .map(|(_, n)| n.toggled() == Some(gpui::accesskit::Toggled::True))
            .unwrap_or_else(|| panic!("a radio button named {name:?}"))
    })
}

/// What `row` of `section` says about its last change.
fn row_status(cx: &mut VisualTestContext, section: UserSection, row: &'static str) -> RowStatus {
    cx.update(|window, cx| {
        dilla_desktop::screens::settings_status::status(
            window.window_handle().window_id(),
            (SectionId::User(section), row.into()),
            cx,
        )
    })
}

/// The row shows its Saved slot now.
fn saved_shows(cx: &mut VisualTestContext, row: &str) -> bool {
    let _ = tree_now(cx);
    let name: &'static str = Box::leak(format!("settings-saved-{row}-saved").into_boxed_str());
    cx.debug_bounds(name).is_some()
}

/// Presses a key as a keyboard does: down, then up.
fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("a key"),
    });
    cx.run_until_parked();
}

// ---- Notifications ----

/// The Servers group's heading holds a Select of every joined server; choosing one shows that server's mode, and each
/// server keeps its own.
#[gpui::test]
fn notifications_server_select_switches_the_server_shown(cx: &mut TestAppContext) {
    let (_host, cx) = open(cx, Which::Notifications, two_servers());
    let tree = tree_now(cx);
    assert_eq!(
        tree.find("ComboBox", "Server")
            .and_then(|n| n.value.as_deref()),
        Some("Midgard Crew"),
        "the select is named Server and shows the first server"
    );
    assert!(radio_checked(cx, "Mentions"), "the first server's default");

    click_node(cx, "RadioButton", "All");
    assert!(radio_checked(cx, "All"), "the first server is on All");

    // The second server: its own default (Mentions), not the first one's All.
    click_node(cx, "ComboBox", "Server");
    click_node(cx, "ListBoxOption", "Northern Lights");
    assert_eq!(
        tree_now(cx)
            .find("ComboBox", "Server")
            .and_then(|n| n.value.as_deref()),
        Some("Northern Lights")
    );
    assert!(
        radio_checked(cx, "Mentions"),
        "the second server shows its own mode"
    );

    click_node(cx, "RadioButton", "Nothing");
    click_node(cx, "ComboBox", "Server");
    click_node(cx, "ListBoxOption", "Midgard Crew");
    assert!(radio_checked(cx, "All"), "the first server kept its mode");
    click_node(cx, "ComboBox", "Server");
    click_node(cx, "ListBoxOption", "Northern Lights");
    assert!(radio_checked(cx, "Nothing"), "and the second kept its own");
}

/// Choosing a mode changes the mode of the server the select shows, and nothing else.
#[gpui::test]
fn notifications_mode_change_names_the_selected_server(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let seen: Rc<RefCell<Vec<Change>>> = Rc::default();
    struct View {
        seen: Rc<RefCell<Vec<Change>>>,
    }
    impl Render for View {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let seen = self.seen.clone();
            let prefs = std::collections::HashMap::<String, String>::new();
            let model = notify::model(&two_servers(), Some(SECOND), &prefs);
            notify::view(
                &model,
                Actions {
                    sink: Rc::new(move |change, _, _| seen.borrow_mut().push(change)),
                    pick: Rc::new(|_, _, _| {}),
                    open_voice: Rc::new(|_, _| {}),
                },
                &Statuses::new(),
            )
        }
    }
    let (_view, cx) = cx.add_window_view({
        let seen = seen.clone();
        move |_, _| View { seen }
    });
    cx.simulate_resize(gpui::size(gpui::px(960.0), gpui::px(900.0)));
    cx.run_until_parked();
    click_node(cx, "RadioButton", "Nothing");
    assert_eq!(
        seen.borrow().as_slice(),
        [Change::ServerMode(SECOND, NotifyMode::Nothing)]
    );
}

/// Sounds are not Notifications' any more: the section says where they went, and its link is a button.
#[gpui::test]
fn notifications_has_no_sounds_rows_and_shows_moved_footnote_link(cx: &mut TestAppContext) {
    let (_host, cx) = open(cx, Which::Notifications, two_servers());
    let tree = tree_now(cx);
    let named = |name: &str| tree.nodes.iter().any(|n| n.label.as_deref() == Some(name));
    assert!(!named("Call sounds"), "no Call sounds row");
    assert!(!named("Ring for calls"), "no ring row");
    assert!(tree.find("Switch", "Call sounds").is_none());
    assert!(tree.find("Switch", "Ring for calls").is_none());
    for group in ["Servers", "This device"] {
        assert!(says(&tree, group), "the {group} group");
    }
    assert!(says(&tree, "Call sounds and ringing moved to "));
    assert!(
        tree.has("Button", "Voice & audio"),
        "the footnote's link opens Voice & audio"
    );
    assert!(says(&tree, "where your speakers are chosen."));
}

// ---- Voice & audio ----

/// The moved rows keep their keys: `notify.sound.voice` off and `notify.sound.ring` on show as off and on, and toggling
/// writes the same keys.
#[gpui::test]
fn call_sounds_and_ring_keep_their_keys_in_voice(cx: &mut TestAppContext) {
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let section = voice_section(&host, cx);
    section.update(cx, |s, cx| {
        s.local_prefs.insert(KEY_SOUND_VOICE.into(), "off".into());
        s.local_prefs.insert(KEY_SOUND_RING.into(), "on".into());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(!switch_on(cx, "Call sounds"), "call sounds read off");
    assert!(switch_on(cx, "Ring for calls"), "the ring reads on");

    click_node(cx, "Switch", "Call sounds");
    click_node(cx, "Switch", "Ring for calls");
    let prefs = section.read_with(cx, |s, _| s.local_prefs.clone());
    assert_eq!(prefs.get(KEY_SOUND_VOICE).map(String::as_str), Some("on"));
    assert_eq!(prefs.get(KEY_SOUND_RING).map(String::as_str), Some("off"));
    assert!(switch_on(cx, "Call sounds"));
    assert!(!switch_on(cx, "Ring for calls"));
    assert!(
        saved_shows(cx, "voice-call-sounds"),
        "the call sounds row says Saved"
    );
    assert!(
        saved_shows(cx, "voice-ring-sound"),
        "the ring row says Saved"
    );
}

/// Input and Output volume are their own rows, and a drag changes nothing until the pointer lets go.
#[gpui::test]
fn volumes_are_two_rows_and_save_on_release_only(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let tree = tree_now(cx);
    let input = tree
        .find("Slider", "Input volume")
        .expect("an Input volume row");
    let output = tree
        .find("Slider", "Output volume")
        .expect("an Output volume row");
    assert!(
        centre_of(input).1 < centre_of(output).1,
        "two rows, input over output"
    );
    let [x, y, w, h] = input.bounds.expect("bounds");
    assert!((w - 180.0).abs() < 8.0, "the track is 180 wide, not {w}");
    let section = voice_section(&host, cx);
    let stored =
        |cx: &mut VisualTestContext| section.read_with(cx, |s, _| s.local.values.input_volume);
    assert_eq!(stored(cx), 100);
    let at = |frac: f64| point(px((x + w * frac) as f32), px((y + h / 2.0) as f32));
    cx.simulate_mouse_down(at(0.2), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(at(0.3), Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_move(at(0.4), Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(stored(cx), 100, "nothing is stored while the pointer drags");
    assert!(
        !saved_shows(cx, "voice-input-volume"),
        "nothing is saved while it drags"
    );
    cx.simulate_mouse_up(at(0.4), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let now = stored(cx);
    assert!(
        (60..=100).contains(&now) && now != 100,
        "released at 40 %: {now}"
    );
    assert!(
        saved_shows(cx, "voice-input-volume"),
        "the release saved it"
    );
}

/// The test is one stacked row: its text and its button on one line, 12 apart, then the meter under them.
#[gpui::test]
fn mic_test_is_a_stacked_row_with_button_12_from_text(cx: &mut TestAppContext) {
    let (_host, cx) = open(cx, Which::Voice, AppState::default());
    let text = cx.debug_bounds("voice-test-text").expect("the row's text");
    let action = cx
        .debug_bounds("voice-test-action")
        .expect("the test button");
    let meter = cx.debug_bounds("voice-threshold").expect("the meter");
    let gap = f32::from(action.left() - text.right());
    assert!(
        (gap - 12.0).abs() < 0.5,
        "the button is 12 from the text, not {gap}"
    );
    assert!(
        (f32::from(action.top() - text.top())).abs() < 6.0,
        "text and button share a line"
    );
    assert!(
        meter.top() >= text.bottom(),
        "the meter is under the text line"
    );
    assert!(meter.top() >= action.bottom(), "and under the button");
    let tree = tree_now(cx);
    assert!(tree.has("Button", "Let’s check"), "the button");
    assert!(says(&tree, "Microphone test"));
}

/// The key button reads "Set key" with no chord and "Change" with one; the stored chord is the same value as before.
#[gpui::test]
fn ptt_key_button_reads_set_key_then_change(cx: &mut TestAppContext) {
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let section = voice_section(&host, cx);
    section.update(cx, |s, cx| s.set(Setting::Mode(InputMode::Ptt), cx));
    cx.run_until_parked();
    let tree = tree_now(cx);
    assert!(says(&tree, "Push to talk key"), "the row");
    let button = |tree: &dilla_parity::a11y::Tree| {
        tree.nodes
            .iter()
            .filter(|n| n.role == "Button")
            .filter_map(|n| n.label.clone())
            .find(|l| l.starts_with("Set key") || l.starts_with("Change"))
            .expect("the key button")
    };
    assert!(button(&tree).starts_with("Set key"), "{}", button(&tree));
    section.update(cx, |s, cx| {
        s.set(Setting::PttChord(Some("ctrl-f14".into())), cx)
    });
    cx.run_until_parked();
    assert!(button(&tree_now(cx)).starts_with("Change"));
    assert_eq!(
        section
            .read_with(cx, |s, _| s.local.values.ptt_chord.clone())
            .as_deref(),
        Some("ctrl-f14"),
        "voice.pttChord holds the same value"
    );
}

/// "Corner" is a Select over the same four corner values, kept in the device's `overlay.corner`.
#[gpui::test]
fn corner_is_a_select_with_the_same_values(cx: &mut TestAppContext) {
    use dilla_client::prefs::{OverlayCorner, OverlayPrefs, Prefs};
    let dir =
        std::env::temp_dir().join(format!("dilla-notify-voice-corner-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    cx.update(|_, cx| dilla_desktop::screens::voice::keys::use_device(Prefs::app(&dir), cx));
    let section = voice_section(&host, cx);
    section.update(cx, |s, cx| {
        s.set_overlay_on(true, cx);
    });
    cx.run_until_parked();
    let tree = tree_now(cx);
    assert!(tree.has("ComboBox", "Corner"), "a Select named Corner");
    assert!(
        tree.find("RadioButton", "Top left").is_none(),
        "no longer a segmented group"
    );
    click_node(cx, "ComboBox", "Corner");
    let options: Vec<String> = tree_now(cx)
        .by_role("ListBoxOption")
        .filter_map(|n| n.label.clone())
        .collect();
    assert_eq!(
        options,
        ["Top left", "Top right", "Bottom left", "Bottom right"]
    );
    click_node(cx, "ListBoxOption", "Bottom left");
    let device = Prefs::app(&dir);
    assert_eq!(OverlayPrefs::corner(&device), OverlayCorner::BottomLeft);
    assert_eq!(
        OverlayCorner::BottomLeft.as_str(),
        "bottom-left",
        "the stored value is the old one"
    );
    assert!(saved_shows(cx, "voice-corner"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A write that is kept says "Saved" in its row; one that is not says the control is back, with Try again.
#[gpui::test]
fn voice_rows_show_saved_and_failed(cx: &mut TestAppContext) {
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let section = voice_section(&host, cx);
    click_node(cx, "Switch", "Echo cancellation");
    assert!(saved_shows(cx, "voice-echo"), "a kept change says Saved");
    assert!(matches!(
        row_status(cx, UserSection::Voice, "voice-echo"),
        RowStatus::Saved { .. }
    ));

    // An out-of-range volume is refused: the row says so and offers to try again.
    cx.update(|window, cx| {
        section.update(cx, |s, cx| {
            s.change_row(
                "voice-input-volume",
                RowChange::Voice(Setting::InputVolume(999)),
                "100%".into(),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    match row_status(cx, UserSection::Voice, "voice-input-volume") {
        RowStatus::Failed {
            message,
            retry_label,
            ..
        } => {
            assert_eq!(message.as_ref(), "Couldn’t save that. It is back to 100%.");
            assert_eq!(retry_label.as_ref(), "Try again");
        }
        _ => panic!("the row says it failed"),
    }
    assert!(tree_now(cx).has("Button", "Try again"));
    assert_eq!(
        section.read_with(cx, |s, _| s.local.values.input_volume),
        100,
        "the stored value is untouched"
    );
}

/// The threshold meter's accessible name. Matched by name: Voice & audio has more sliders than the two volumes (App sounds
/// volume comes before the meter), so "any other slider" is not the meter.
const THRESHOLD_METER: &str = "Sensitivity threshold";

/// The numeric value of the slider named `name` (the threshold meter when `name` is None), as the accessibility tree holds it.
fn slider_value(cx: &mut VisualTestContext, name: Option<&str>) -> f64 {
    let _ = tree_now(cx);
    cx.update(|window, _| {
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == gpui::accesskit::Role::Slider
                    && match name {
                        Some(name) => n.label() == Some(name),
                        None => n.label() == Some(THRESHOLD_METER),
                    }
            })
            .and_then(|(_, n)| n.numeric_value())
            .expect("a slider with a value")
    })
}

/// Drags a control (its bounds) from 20 % to 40 % of its width and lets go.
fn drag_release(cx: &mut VisualTestContext, bounds: [f64; 4]) {
    use gpui::{Modifiers, MouseButton, point, px};
    let [x, y, w, h] = bounds;
    let at = |frac: f64| point(px((x + w * frac) as f32), px((y + h / 2.0) as f32));
    cx.simulate_mouse_down(at(0.2), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(at(0.3), Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_move(at(0.4), Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(at(0.4), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

/// README section 4: "On failure the control goes back". A volume that is dragged and let go while the write is refused
/// is drawn at the stored value again, and its row says "It is back to ..." with Try again.
#[gpui::test]
fn a_refused_volume_release_puts_the_thumb_back(cx: &mut TestAppContext) {
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let section = voice_section(&host, cx);
    let value_of = |cx: &mut VisualTestContext| slider_value(cx, Some("Input volume"));
    let before = value_of(cx);
    section.update(cx, |s, _| s.refuse_writes = true);
    let bounds = tree_now(cx)
        .find("Slider", "Input volume")
        .and_then(|n| n.bounds)
        .expect("bounds");
    drag_release(cx, bounds);
    assert_eq!(
        value_of(cx),
        before,
        "the thumb is back at the stored value"
    );
    match row_status(cx, UserSection::Voice, "voice-input-volume") {
        RowStatus::Failed { message, .. } => assert!(
            message.contains("It is back to"),
            "the row says it is back: {message}"
        ),
        _ => panic!("the row says it failed"),
    }
    assert!(tree_now(cx).has("Button", "Try again"));
    assert!(
        section.read_with(cx, |s, _| s.error.is_none()),
        "no banner stacks on the row's message"
    );

    // Once the write can be kept, the same release moves it.
    section.update(cx, |s, _| s.refuse_writes = false);
    drag_release(cx, bounds);
    assert_ne!(value_of(cx), before, "a kept release moves the thumb");
}

/// The threshold meter's drag works the same, and its row (the microphone test's) now shows what it says: the message in
/// place of the hint with Try again, then Saved.
#[gpui::test]
fn a_refused_threshold_release_puts_the_line_back_and_the_test_row_says_so(
    cx: &mut TestAppContext,
) {
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let section = voice_section(&host, cx);
    section.update(cx, |s, cx| s.set(Setting::SensitivityAuto(false), cx));
    cx.run_until_parked();
    let bounds_of = |cx: &mut VisualTestContext| {
        tree_now(cx)
            .nodes
            .iter()
            .find(|n| n.role == "Slider" && n.label.as_deref() == Some(THRESHOLD_METER))
            .and_then(|n| n.bounds)
            .expect("the threshold meter")
    };
    let meter = |cx: &mut VisualTestContext| (slider_value(cx, None), bounds_of(cx));
    let (before, bounds) = meter(cx);
    section.update(cx, |s, _| s.refuse_writes = true);
    drag_release(cx, bounds);
    assert_eq!(
        meter(cx).0,
        before,
        "the line is back at the stored threshold"
    );
    match row_status(cx, UserSection::Voice, "voice-test") {
        RowStatus::Failed { message, .. } => {
            assert!(message.contains("It is back to"), "{message}")
        }
        _ => panic!("the test row says it failed"),
    }
    assert!(
        tree_now(cx).has("Button", "Try again"),
        "the mic test row offers Try again"
    );

    section.update(cx, |s, _| s.refuse_writes = false);
    click_node(cx, "Button", "Try again");
    assert!(
        matches!(
            row_status(cx, UserSection::Voice, "voice-test"),
            RowStatus::Saved { .. }
        ),
        "the retry saved"
    );
    assert!(
        saved_shows(cx, "voice-test"),
        "the mic test row shows Saved"
    );
    assert!(!tree_now(cx).has("Button", "Try again"));
}

/// A write a row reports shows once: no section banner next to the row's own message.
#[gpui::test]
fn a_failed_row_write_raises_no_banner(cx: &mut TestAppContext) {
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let section = voice_section(&host, cx);
    section.update(cx, |s, _| s.refuse_writes = true);
    click_node(cx, "Switch", "Echo cancellation");
    assert!(matches!(
        row_status(cx, UserSection::Voice, "voice-echo"),
        RowStatus::Failed { .. }
    ));
    assert!(section.read_with(cx, |s, _| s.error.is_none()));
    assert!(cx.debug_bounds("voice-error").is_none(), "no banner");
}

/// The push-to-talk key goes in through the capture a person uses (the set-key button, then the key): saved, the row says
/// Saved and the button reads Change.
#[gpui::test]
fn ptt_key_captured_is_saved_with_a_saved_row(cx: &mut TestAppContext) {
    let (host, cx) = open(cx, Which::Voice, AppState::default());
    let section = voice_section(&host, cx);
    section.update(cx, |s, cx| s.set(Setting::Mode(InputMode::Ptt), cx));
    cx.run_until_parked();
    let button = |cx: &mut VisualTestContext| {
        tree_now(cx)
            .nodes
            .iter()
            .filter(|n| n.role == "Button")
            .filter_map(|n| n.label.clone())
            .find(|l| l.starts_with("Set key") || l.starts_with("Change"))
            .expect("the key button")
    };
    assert!(button(cx).starts_with("Set key"));
    cx.update(|window, cx| section.update(cx, |s, cx| s.toggle_capture(window, cx)));
    cx.run_until_parked();
    cx.update(|window, cx| {
        section.update(cx, |s, cx| {
            s.capture_key(
                "f14",
                dilla_client::features::voice_prefs::ptt::HeldModifiers::default(),
                window,
                cx,
            )
        })
    });
    cx.run_until_parked();
    assert!(
        section
            .read_with(cx, |s, _| s.local.values.ptt_chord.clone())
            .is_some(),
        "the chord is stored"
    );
    assert!(matches!(
        row_status(cx, UserSection::Voice, "voice-ptt-key"),
        RowStatus::Saved { .. }
    ));
    assert!(saved_shows(cx, "voice-ptt-key"), "the row shows Saved");
    assert!(button(cx).starts_with("Change"));
}

/// The footnote's link is a way out like the nav's: with a draft in the open section it asks first, Keep editing stays,
/// Discard opens Voice & audio.
#[gpui::test]
fn the_footnote_link_out_of_a_dirty_draft_asks_first(cx: &mut TestAppContext) {
    let (host, cx, _routes) =
        crate::frame_app::lone_user_host(cx, UserSection::Notifications, two_servers(), None);
    let ws = host.read_with(cx, |h, _| h.workspace());
    crate::frame_app::attach(&ws, true);
    cx.run_until_parked();
    click_node(cx, "Button", "Voice & audio");
    assert!(ws.borrow().prompt().is_some(), "the link asks first");
    assert_eq!(
        host.read_with(cx, |h, _| h.section()),
        UserSection::Notifications
    );
    click_node(cx, "Button", "Keep editing");
    assert_eq!(
        host.read_with(cx, |h, _| h.section()),
        UserSection::Notifications
    );
    click_node(cx, "Button", "Voice & audio");
    click_node(cx, "Button", "Discard changes");
    assert_eq!(host.read_with(cx, |h, _| h.section()), UserSection::Voice);
}

// ---- accessibility ----

/// The names and the focus order of both sections: the tree lints clean, and Tab visits the controls top to bottom.
#[gpui::test]
fn notify_voice_a11y_lint_clean(cx: &mut TestAppContext) {
    for which in [Which::Notifications, Which::Voice] {
        let (host, cx) = open(cx, which, two_servers());
        let tree = tree_now(cx);
        let lint = tree.lint();
        assert!(
            lint.is_empty(),
            "{:?}",
            lint.iter()
                .map(|v| (v.rule, v.node.clone()))
                .collect::<Vec<_>>()
        );
        // Tab through the whole section: each stop is below the one before, or on its line and to its right.
        let root = host.read_with(cx, |h, _| h.root.clone());
        cx.update(|w, cx| root.focus(w, cx));
        let mut last = (f64::MIN, f64::MIN);
        let mut visited: Vec<String> = Vec::new();
        let mut came_round = false;
        for step in 0..120 {
            press(cx, "tab");
            let tree = tree_now(cx);
            let Some(node) = tree.focused() else { break };
            let Some([x, y, _, h]) = node.bounds else {
                continue;
            };
            let centre = (y + h / 2.0, x);
            if visited
                .first()
                .is_some_and(|first| Some(first.as_str()) == node.name())
                && step > 0
            {
                came_round = true; // the walk came round to its first stop
                break;
            }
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
            "{which:?}: the whole section was walked ({} stops): {visited:?}",
            visited.len()
        );
    }
}
