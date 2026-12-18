//! Task 7: Profile and Appearance on the redesign's rows (README §4 to §6). Profile's text is a draft that waits for the
//! draft bar's Save (no more autosave), every way out of it asks first, and Save sends all of it in one call; the picture
//! still saves at once through the crop dialog and is never part of the draft; the preview card sits 248 wide, 24 from the
//! form, and drops under it below 860. Appearance has no Theme row; Animations (Match system, Reduce, Full) is the same
//! `reduceMotion` pref; Density keeps its pref; each row says Saved, or that it is back, with Try again.

use std::rc::Rc;
use std::time::Duration;

use dilla_client::features::profile::ProfilePatch;
use dilla_client::state::profile::{DensitySetting, MotionSetting, MyProfile};
use dilla_client::state::{AppState, UserId};
use dilla_desktop::router::UserSection;
use dilla_desktop::screens::picture_flow::{self, Op, TestPictures};
use dilla_desktop::screens::settings_host::{self, UserSettingsHost};
use dilla_desktop::screens::settings_status;
use dilla_desktop::screens::user_settings::section::{ProfileCall, TestProfile, set_test_profile};
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::t;
use dilla_desktop_ui::components::settings::footer::{DraftState, draft_border};
use dilla_desktop_ui::components::settings::row::RowStatus;
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use crate::frame_app::{click_selector, focused, lone_user_host, press, redraw, type_into};
use crate::support::{click_node, says, tree_now};

// ---- helpers ----

/// Ada, with a stored profile (display name "Ada", no status, no bio).
fn ada() -> AppState {
    let mut s = AppState::default();
    s.account.username = "ada".into();
    s.account.user_id = Some(UserId([3; 16]));
    s.profile.me = Some(MyProfile {
        display: "Ada".into(),
        status_msg: String::new(),
        bio: String::new(),
    });
    s
}

/// The You host on `section` over `state`, its Profile and Appearance calls recorded instead of sent.
fn open(
    cx: &mut TestAppContext,
    section: UserSection,
    state: AppState,
) -> (
    Entity<UserSettingsHost>,
    &mut VisualTestContext,
    Rc<TestProfile>,
) {
    let (host, vcx, _) = lone_user_host(cx, section, state, None);
    let test = Rc::new(TestProfile::default());
    {
        let test = test.clone();
        vcx.update(move |window, cx| {
            set_test_profile(window.window_handle().window_id(), test, cx)
        });
    }
    redraw(vcx);
    (host, vcx, test)
}

fn bounds(vcx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 0.5
}

/// The accessible description of the node labelled `label` (a row's hint).
fn description_of(vcx: &mut VisualTestContext, label: &str) -> Option<String> {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .and_then(|(_, n)| n.description().map(str::to_owned))
    })
}

fn row_status(vcx: &mut VisualTestContext, row: &'static str) -> RowStatus {
    vcx.update(move |window, cx| {
        settings_status::status(
            window.window_handle().window_id(),
            (SectionId::User(UserSection::Appearance), row.into()),
            cx,
        )
    })
}

fn wait(vcx: &mut VisualTestContext, d: Duration) {
    vcx.executor().advance_clock(d);
    vcx.run_until_parked();
    redraw(vcx);
}

// ---- Profile ----

/// Review focus: Profile never saves on its own. Typing and waiting 5 s sends nothing and the draft bar says "Unsaved
/// changes"; leaving asks first and Keep editing keeps every field; Save then sends one call with all three fields.
#[gpui::test]
fn profile_waits_for_save_and_never_autosaves(cx: &mut TestAppContext) {
    let (host, vcx, test) = open(cx, UserSection::Profile, ada());
    let ws = host.read_with(vcx, |h, _| h.workspace());

    type_into(vcx, t("profile.display.label"), " L");
    wait(vcx, Duration::from_secs(5));
    assert!(test.calls.borrow().is_empty(), "no save on its own");
    assert!(tree_now(vcx).has("Status", "Unsaved changes"));
    assert!(ws.borrow().flags().is_some_and(|f| f.dirty && f.can_save));

    // A way out asks first; Keep editing keeps the draft and sends nothing.
    click_selector(vcx, "nav-item-devices");
    assert!(ws.borrow().prompt().is_some(), "leaving asks first");
    click_node(vcx, "Button", "Keep editing");
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Profile
    );
    assert!(
        test.calls.borrow().is_empty(),
        "nothing sent on the way out"
    );

    type_into(vcx, t("profile.status.label"), " at the desk");
    type_into(vcx, t("profile.bio.label"), "Hello");
    wait(vcx, Duration::from_secs(5));
    assert!(test.calls.borrow().is_empty(), "still nothing sent");

    click_node(vcx, "Button", "Save");
    redraw(vcx);
    assert_eq!(
        *test.calls.borrow(),
        vec![ProfileCall::Update(ProfilePatch {
            display: Some("Ada L".into()),
            status_msg: Some("at the desk".into()),
            bio: Some("Hello".into()),
        })],
        "one call with all three fields"
    );
    assert!(
        tree_now(vcx).has("Status", "Saved"),
        "the draft bar says Saved"
    );
    assert!(ws.borrow().flags().is_some_and(|f| !f.dirty && !f.busy));
    wait(vcx, Duration::from_secs(5));
    assert_eq!(test.calls.borrow().len(), 1, "and nothing after");
}

/// A Save that fails keeps the draft (nothing typed is lost) and says why; Save sends it again.
#[gpui::test]
fn profile_failed_save_keeps_the_draft(cx: &mut TestAppContext) {
    let (host, vcx, test) = open(cx, UserSection::Profile, ada());
    let ws = host.read_with(vcx, |h, _| h.workspace());
    test.fail.set(true);
    type_into(vcx, t("profile.bio.label"), "Hello");
    click_node(vcx, "Button", "Save");
    redraw(vcx);
    assert_eq!(test.calls.borrow().len(), 1);
    assert!(says(&tree_now(vcx), t("profile.error.save")));
    assert!(ws.borrow().flags().is_some_and(|f| f.dirty && f.can_save));
    // README §4: the draft bar stays, in its failed state, with Reset and Save.
    let tree = tree_now(vcx);
    assert!(
        tree.has("Status", t("settingsRedesign.draft.failed")),
        "the bar says the save failed"
    );
    assert!(tree.has("Button", "Reset") && tree.has("Button", "Save"));
    assert_eq!(
        settings_host::draft_state(&ws.borrow(), false),
        Some(DraftState::Failed)
    );
    assert_eq!(
        draft_border(DraftState::Failed),
        dilla_desktop_ui::tokens::color::DANGER_BORDER,
        "edged danger-border"
    );
    test.fail.set(false);
    click_node(vcx, "Button", "Save");
    redraw(vcx);
    assert_eq!(
        test.calls.borrow().last(),
        Some(&ProfileCall::Update(ProfilePatch {
            bio: Some("Hello".into()),
            ..ProfilePatch::default()
        }))
    );
}

/// Reset puts the stored profile back in the fields.
#[gpui::test]
fn profile_reset_puts_the_stored_text_back(cx: &mut TestAppContext) {
    let (host, vcx, test) = open(cx, UserSection::Profile, ada());
    let ws = host.read_with(vcx, |h, _| h.workspace());
    type_into(vcx, t("profile.display.label"), " L");
    click_node(vcx, "Button", "Reset");
    redraw(vcx);
    let tree = tree_now(vcx);
    let display = tree
        .nodes
        .iter()
        .find(|n| n.role == "TextInput" && n.name() == Some(t("profile.display.label")))
        .expect("the display name field");
    assert_eq!(display.value.as_deref(), Some("Ada"));
    assert!(ws.borrow().flags().is_some_and(|f| !f.dirty));
    assert!(test.calls.borrow().is_empty());
}

/// METRICS.md "Section layouts": the preview is 248 wide and 24 from the form, top aligned; below an 860 wide window it
/// drops under the form.
#[gpui::test]
fn profile_two_columns_preview_248_gap_24_and_drops_under_below_860(cx: &mut TestAppContext) {
    let (_host, vcx, _test) = open(cx, UserSection::Profile, ada());
    let form = bounds(vcx, "profile-form");
    let preview = bounds(vcx, "profile-preview");
    assert!(near(preview.size.width, gpui::px(248.0)), "{preview:?}");
    assert!(
        near(preview.left() - form.right(), gpui::px(24.0)),
        "{form:?} {preview:?}"
    );
    assert!(near(preview.top(), form.top()));

    vcx.simulate_resize(gpui::size(gpui::px(800.0), gpui::px(800.0)));
    vcx.run_until_parked();
    redraw(vcx);
    let form = bounds(vcx, "profile-form");
    let preview = bounds(vcx, "profile-preview");
    assert!(near(preview.size.width, gpui::px(248.0)));
    assert!(
        near(preview.top() - form.bottom(), gpui::px(24.0)),
        "under the form: {form:?} {preview:?}"
    );
    assert!(near(preview.left(), form.left()));
}

/// README §5: the picture row's hint, and a crop dialog's save goes at once, outside the draft.
#[gpui::test]
fn picture_row_hint_and_immediate_change(cx: &mut TestAppContext) {
    let (host, vcx, test) = open(cx, UserSection::Profile, ada());
    let ws = host.read_with(vcx, |h, _| h.workspace());
    assert_eq!(
        t("settingsRedesign.profile.pictureHint"),
        "Choose an image, or drop one here."
    );
    assert_eq!(
        description_of(vcx, t("avatar.row.label")).as_deref(),
        Some("Choose an image, or drop one here.")
    );
    // The picture leads the row; Change is at its right.
    let drop = bounds(vcx, "profile-picture-drop");
    let change = bounds(vcx, "profile-picture-change");
    assert!(drop.right() < change.left());

    let dir = std::env::temp_dir().join(format!("dilla-t7-picture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("wide.png");
    image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 60, 90, 255]))
        .save(&png)
        .unwrap();
    let pictures = Rc::new(TestPictures::default());
    *pictures.picked.borrow_mut() = Some(png);
    {
        let pictures = pictures.clone();
        vcx.update(move |window, cx| {
            picture_flow::set_test_pictures(window.window_handle().window_id(), pictures, cx)
        });
    }
    click_selector(vcx, "profile-picture-change");
    click_selector(vcx, "crop-save");
    redraw(vcx);
    assert!(
        matches!(pictures.ops.borrow().as_slice(), [Op::SetOwn { .. }]),
        "saved at once"
    );
    assert!(
        ws.borrow().flags().is_none_or(|f| !f.dirty && !f.busy),
        "not part of the draft"
    );
    assert!(vcx.debug_bounds("draft-bar").is_none(), "no draft bar");
    assert!(test.calls.borrow().is_empty(), "no profile call");
}

// ---- Appearance ----

/// Spec decision 4: the Theme row is gone; Layout holds Density and Motion holds Animations, each with its hint.
#[gpui::test]
fn appearance_has_no_theme_row(cx: &mut TestAppContext) {
    let (_host, vcx, _test) = open(cx, UserSection::Appearance, ada());
    let tree = tree_now(vcx);
    assert!(
        !tree
            .nodes
            .iter()
            .any(|n| n.name() == Some(t("appearance.theme.label")))
    );
    assert!(
        vcx.debug_bounds("settings-row-appearance-theme-row")
            .is_none()
    );
    assert!(
        vcx.debug_bounds("segmented-appearance-theme-signal")
            .is_none()
    );
    assert!(tree.has("Heading", "Layout") && tree.has("Heading", "Motion"));
    assert!(says(&tree, "How Dilla looks and moves on this device."));
    assert_eq!(
        description_of(vcx, "Density").as_deref(),
        Some("Compact fits more messages and channels on screen.")
    );
    assert_eq!(
        description_of(vcx, "Animations").as_deref(),
        Some("Reduce turns off movement across Dilla, except the microphone level.")
    );
    assert!(!says(&tree_now(vcx), t("workspace.preference.pending")));
}

/// Animations is the same `reduceMotion` pref: Reduce sends `On`, Full `Off`, Match system `System`; a stored `On` shows
/// Reduce chosen.
#[gpui::test]
fn animations_options_map_to_the_same_motion_pref(cx: &mut TestAppContext) {
    // Opens on Full (the pref's `Off`), so every click below is a real change of the stored choice.
    let mut full = ada();
    full.profile.reduce_motion = MotionSetting::Off;
    let (_host, vcx, test) = open(cx, UserSection::Appearance, full);
    let tree = tree_now(vcx);
    for label in ["Match system", "Reduce", "Full"] {
        assert!(tree.has("RadioButton", label), "{label}");
    }
    assert!(
        vcx.debug_bounds("segmented-appearance-motion-off-checked")
            .is_some(),
        "a stored Off shows Full chosen"
    );
    click_selector(vcx, "segmented-appearance-motion-on");
    click_selector(vcx, "segmented-appearance-motion-system");
    assert_eq!(
        *test.calls.borrow(),
        vec![
            ProfileCall::Motion(MotionSetting::On),
            ProfileCall::Motion(MotionSetting::System),
        ]
    );
    // From the default (Match system), Full sends `Off`.
    let (_host, vcx, test) = open(cx, UserSection::Appearance, ada());
    click_selector(vcx, "segmented-appearance-motion-off");
    assert_eq!(
        *test.calls.borrow(),
        vec![ProfileCall::Motion(MotionSetting::Off)]
    );

    let mut reduced = ada();
    reduced.profile.reduce_motion = MotionSetting::On;
    let (host, vcx, _test) = open(cx, UserSection::Appearance, reduced);
    assert!(
        vcx.debug_bounds("segmented-appearance-motion-on-checked")
            .is_some(),
        "Reduce is chosen"
    );
    let _ = host;
}

/// Density keeps its pref (`set_density`) and its row says Saved.
#[gpui::test]
fn density_keeps_its_pref_and_shows_saved(cx: &mut TestAppContext) {
    let (_host, vcx, test) = open(cx, UserSection::Appearance, ada());
    click_selector(vcx, "segmented-appearance-density-compact");
    redraw(vcx);
    assert_eq!(
        *test.calls.borrow(),
        vec![ProfileCall::Density(DensitySetting::Compact)]
    );
    match row_status(vcx, "density") {
        RowStatus::Saved { label, .. } => assert_eq!(label.as_ref(), "Saved"),
        _ => panic!("the row says Saved"),
    }
    // The row's "Saved" slot shows beside the control (it is said once, through the announcer).
    assert!(
        vcx.debug_bounds("settings-saved-appearance-density-row-saved")
            .is_some(),
        "the Saved slot shows"
    );
}

/// README §4: a choice that did not save is back where it was, the hint says so, and Try again sends it again.
#[gpui::test]
fn appearance_failure_restores_and_offers_try_again(cx: &mut TestAppContext) {
    let (_host, vcx, test) = open(cx, UserSection::Appearance, ada());
    test.fail.set(true);
    click_selector(vcx, "segmented-appearance-density-compact");
    redraw(vcx);
    match row_status(vcx, "density") {
        RowStatus::Failed { message, .. } => {
            assert_eq!(
                message.as_ref(),
                "Couldn’t save that. It is back to Regular."
            )
        }
        _ => panic!("the row says it failed"),
    }
    assert!(
        vcx.debug_bounds("segmented-appearance-density-regular-checked")
            .is_some(),
        "Regular is chosen again"
    );
    click_node(vcx, "Button", "Try again");
    assert_eq!(
        *test.calls.borrow(),
        vec![
            ProfileCall::Density(DensitySetting::Compact),
            ProfileCall::Density(DensitySetting::Compact),
        ],
        "Try again sends it again"
    );

    click_selector(vcx, "segmented-appearance-motion-off");
    redraw(vcx);
    match row_status(vcx, "motion") {
        RowStatus::Failed { message, .. } => {
            assert_eq!(
                message.as_ref(),
                "Couldn’t save that. It is back to Match system."
            )
        }
        _ => panic!("the motion row says it failed"),
    }
}

// ---- accessibility ----

/// Both sections keep `Tree::lint` clean, and Tab walks their controls in visual order.
#[gpui::test]
fn profile_and_appearance_a11y_lint_clean(cx: &mut TestAppContext) {
    let (_host, vcx, _test) = open(cx, UserSection::Profile, ada());
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Profile");
    // From the display name: back to Change, then forward through the three fields.
    type_into(vcx, t("profile.display.label"), "");
    press(vcx, "shift-tab");
    let mut walk = vec![focused(vcx).map(|(_, n)| n).unwrap_or_default()];
    for _ in 0..3 {
        press(vcx, "tab");
        walk.push(focused(vcx).map(|(_, n)| n).unwrap_or_default());
    }
    assert_eq!(
        walk,
        [
            t("avatar.change"),
            t("profile.display.label"),
            t("profile.status.label"),
            t("profile.bio.label"),
        ]
    );

    let (_host, vcx, _test) = open(cx, UserSection::Appearance, ada());
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Appearance");
    // One stop per group, on its chosen option: Density, then Animations.
    click_selector(vcx, "segmented-appearance-density-regular-checked");
    let first = focused(vcx).map(|(_, n)| n);
    press(vcx, "tab");
    let second = focused(vcx).map(|(_, n)| n);
    assert_eq!(first.as_deref(), Some("Regular"));
    assert_eq!(second.as_deref(), Some("Match system"));
}
