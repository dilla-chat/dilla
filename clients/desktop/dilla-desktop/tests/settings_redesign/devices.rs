//! Task 8: Devices & sync on the redesign's rows (README §4 to §7, the `s_devices` prototype). The devices split into
//! This device and Other devices (with its note); each row says "Active now · {id6}" (sentence case), has a visible
//! Rename button named "Rename {name}" that opens the rename dialog (focus in its field) and sends the same
//! `client.devices().rename(id, label)` as the context menu, which stays. The Sync group has the "Sync" row with an On or
//! Off tag and the status sentence in its hint, its button runs the same call as before; History backup shows its usage as
//! the row's value; `/settings/sync` lands on the Sync group; the unlisted-device confirm's cancel reads "Cancel".

use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use dilla_client::state::DeviceId;
use dilla_client::state::account::{SyncState, SyncStatus};
use dilla_client::state::profile::DeviceEntry;
use dilla_client::state::restore::ArchiveUsage;
use dilla_client::state::{AppState, UserId};
use dilla_desktop::router::{Route, UserSection};
use dilla_desktop::screens::user_settings::UserSettings;
use dilla_desktop::screens::user_settings::devices::meta_of;
use dilla_desktop::screens::user_settings::section::{ProfileCall, TestProfile, set_test_profile};
use dilla_desktop::screens::user_settings::sync::tag_of;
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::tag::TagTone;
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use crate::frame_app::{
    focused, lone_user_host, press, redraw, screen, shell_app, shell_app_with, user_host,
};
use crate::support::{centre_of, click_node, says, tree_now, user_view};

// ---- helpers ----

/// The frozen clock.
const NOW: u64 = 1_800_000_000;
const OWN: DeviceId = DeviceId([0xd3; 16]);
const LAPTOP: DeviceId = DeviceId([0x8b; 16]);
const KIOSK: DeviceId = DeviceId([0x5c; 16]);

fn device(
    id: DeviceId,
    own: bool,
    label: Option<&str>,
    last_seen: u64,
    listed: bool,
) -> DeviceEntry {
    DeviceEntry {
        id,
        tier: 1,
        signer_tier: 1,
        last_seen,
        revoked_at: None,
        label: label.map(str::to_owned),
        listed,
        own,
    }
}

/// Ada on "Ulmtop" (this device), with her laptop (listed, seen yesterday) and a kiosk no signed list names (seen three
/// weeks ago); sync on, last two minutes ago; the archive's use and quota known.
fn ada(sync: SyncStatus) -> AppState {
    let mut s = AppState::default();
    s.account.username = "ada".into();
    s.account.user_id = Some(UserId([3; 16]));
    s.account.device_id = Some(OWN);
    s.account.sync = SyncState {
        status: sync,
        checked: true,
    };
    s.profile.devices = vec![
        device(OWN, true, Some("Ulmtop"), NOW, true),
        device(LAPTOP, false, Some("Ada's laptop"), NOW - 86_400, true),
        device(KIOSK, false, None, NOW - 3 * 604_800, false),
    ];
    s.archive_usage = Some(ArchiveUsage {
        used: 2 * 1_048_576,
        quota: Some(100 * 1_048_576),
    });
    s
}

fn synced() -> SyncStatus {
    SyncStatus::Idle {
        last: UNIX_EPOCH + Duration::from_secs(NOW - 120),
    }
}

/// Devices & sync over `state` at [`NOW`], its client calls recorded instead of sent.
fn open(
    cx: &mut TestAppContext,
    state: AppState,
) -> (
    Entity<UserSettings>,
    &mut VisualTestContext,
    Rc<TestProfile>,
) {
    let (view, vcx) = user_view(cx, UserSection::Devices, state, NOW);
    let test = Rc::new(TestProfile::default());
    {
        let test = test.clone();
        vcx.update(move |window, cx| {
            set_test_profile(window.window_handle().window_id(), test, cx)
        });
    }
    redraw(vcx);
    (view, vcx, test)
}

/// Devices & sync in the You host (its frame moves the focus on Tab), its client calls recorded instead of sent.
fn open_in_host(
    cx: &mut TestAppContext,
    state: AppState,
) -> (&mut VisualTestContext, Rc<TestProfile>) {
    let (_host, vcx, _) = lone_user_host(cx, UserSection::Devices, state, None);
    let test = Rc::new(TestProfile::default());
    {
        let test = test.clone();
        vcx.update(move |window, cx| {
            set_test_profile(window.window_handle().window_id(), test, cx)
        });
    }
    redraw(vcx);
    (vcx, test)
}

/// The rename calls recorded (the host also reads the device list on opening).
fn renames(test: &TestProfile) -> Vec<ProfileCall> {
    test.calls
        .borrow()
        .iter()
        .filter(|c| matches!(c, ProfileCall::RenameDevice(..)))
        .cloned()
        .collect()
}

/// How many times the device list was read.
fn reads(test: &TestProfile) -> usize {
    test.calls
        .borrow()
        .iter()
        .filter(|c| matches!(c, ProfileCall::RefreshDevices))
        .count()
}

/// Whether any node's label or value says an error code (`E_…`).
fn says_a_code(vcx: &mut VisualTestContext) -> bool {
    tree_now(vcx).nodes.iter().any(|n| {
        [n.label.as_deref(), n.value.as_deref()]
            .into_iter()
            .flatten()
            .any(|s| s.contains("E_"))
    })
}

/// Tabs from where the focus is (the frame's start) until `name` has it; the names walked on the way.
fn tab_to(vcx: &mut VisualTestContext, name: &str) -> Vec<String> {
    let mut walked = Vec::new();
    for _ in 0..40 {
        press(vcx, "tab");
        let now = focused(vcx).map(|(_, n)| n).unwrap_or_default();
        walked.push(now.clone());
        if now == name {
            break;
        }
    }
    walked
}

fn bounds(vcx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn inside(node: [f64; 4], outer: Bounds<Pixels>) -> bool {
    let (x, y) = (node[0] + node[2] / 2.0, node[1] + node[3] / 2.0);
    x >= f64::from(f32::from(outer.left()))
        && x <= f64::from(f32::from(outer.right()))
        && y >= f64::from(f32::from(outer.top()))
        && y <= f64::from(f32::from(outer.bottom()))
}

/// The bounds of the node of `role` named `name`.
fn node_bounds(vcx: &mut VisualTestContext, role: &str, name: &str) -> [f64; 4] {
    let tree = tree_now(vcx);
    tree.find(role, name)
        .unwrap_or_else(|| panic!("a {role} named {name:?}"))
        .bounds
        .expect("bounds")
}

/// The accessible description of the node of `role` labelled `label` (a row's hint, a device row's meta line).
fn description_of(vcx: &mut VisualTestContext, role: &str, label: &str) -> Option<String> {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label) && format!("{:?}", n.role()) == role)
            .and_then(|(_, n)| n.description().map(str::to_owned))
    })
}

/// This device's row: named by the device and its "This device" tag.
fn own_row() -> String {
    format!("Ulmtop, {}", t("devices.thisBrowser"))
}

/// The kiosk's row: named by the device and its state.
fn kiosk_row() -> String {
    format!("Unnamed device, {}", t("devices.unlisted"))
}

fn right_click(vcx: &mut VisualTestContext, at: [f64; 4]) {
    let (x, y) = ((at[0] + 4.0) as f32, (at[1] + at[3] / 2.0) as f32);
    vcx.simulate_mouse_down(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.simulate_mouse_up(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
}

/// The button of `name` on the same line as the node `beside` (two rows each have a "Remove").
fn click_beside(vcx: &mut VisualTestContext, name: &str, beside: [f64; 4]) {
    let tree = tree_now(vcx);
    let mid = beside[1] + beside[3] / 2.0;
    let node = tree
        .nodes
        .iter()
        .find(|n| {
            n.role == "Button"
                && n.name() == Some(name)
                && n.bounds.is_some_and(|b| b[1] <= mid && mid <= b[1] + b[3])
        })
        .unwrap_or_else(|| panic!("a {name:?} beside {beside:?}"));
    let (x, y) = centre_of(node);
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
}

// ---- groups and rows ----

/// README §5: the device rows split into two groups, This device and Other devices, the second with its note; then Sync.
#[gpui::test]
fn devices_split_into_this_and_other_with_note(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ada(synced()));
    let tree = tree_now(vcx);
    for heading in [
        t("settingsRedesign.devices.group.this"),
        t("settingsRedesign.devices.group.other"),
        t("settingsRedesign.devices.group.sync"),
    ] {
        assert!(
            tree.find("Heading", heading).is_some(),
            "the {heading} group"
        );
    }
    assert!(
        tree.find("Heading", t("settingsRedesign.nav.devicesSync"))
            .is_some()
    );
    assert!(
        says(&tree, t("settingsRedesign.devices.intro")),
        "the new intro"
    );
    assert!(
        says(&tree, t("settingsRedesign.devices.other.note")),
        "Other devices has its note"
    );

    let this = bounds(vcx, "devices-group-this");
    let other = bounds(vcx, "devices-group-other");
    let sync = bounds(vcx, "settings-anchor-sync");
    assert!(
        this.bottom() <= other.top() && other.bottom() <= sync.top(),
        "in that order"
    );
    assert!(inside(node_bounds(vcx, "Button", "Rename Ulmtop"), this));
    assert!(!inside(node_bounds(vcx, "Button", "Rename Ulmtop"), other));
    assert!(inside(
        node_bounds(vcx, "Button", "Rename Ada's laptop"),
        other
    ));
    assert!(inside(
        node_bounds(vcx, "Button", "Rename Unnamed device"),
        other
    ));
    // This device signs out, the others are removed.
    let sign_out = node_bounds(vcx, "Button", t("workspace.signOut"));
    assert!(inside(sign_out, this));
}

/// README §4: Rename is a visible button on each row, its name says which device; it opens today's rename dialog. The
/// context menu stays (right click), its Rename opens the same dialog.
#[gpui::test]
fn rename_is_a_visible_named_button(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ada(synced()));
    let tree = tree_now(vcx);
    for name in [
        "Rename Ulmtop",
        "Rename Ada's laptop",
        "Rename Unnamed device",
    ] {
        let b = tree
            .find("Button", name)
            .unwrap_or_else(|| panic!("{name}"));
        assert!(b.focus, "{name} is a tab stop");
    }
    click_node(vcx, "Button", "Rename Ada's laptop");
    let tree = tree_now(vcx);
    assert!(
        tree.find("Dialog", t("devices.renameTitle")).is_some(),
        "the rename dialog"
    );
    assert_eq!(
        tree.nodes
            .iter()
            .find(|n| n.role == "TextInput" && n.name() == Some(t("devices.renameLabel")))
            .and_then(|n| n.value.clone())
            .as_deref(),
        Some("Ada's laptop"),
        "it starts on the current name"
    );
    press(vcx, "escape");
    assert!(
        tree_now(vcx)
            .find("Dialog", t("devices.renameTitle"))
            .is_none()
    );

    // The context menu is still there.
    let laptop_row = node_bounds(vcx, "Group", "Ada's laptop");
    right_click(vcx, laptop_row);
    click_node(vcx, "MenuItem", t("devices.rename"));
    assert!(
        tree_now(vcx)
            .find("Dialog", t("devices.renameTitle"))
            .is_some()
    );
}

/// README §5: the meta line is sentence case, "Active now · {id6}" for this device, "Active {when} · {id6}" for another.
#[gpui::test]
fn meta_line_is_sentence_case(cx: &mut TestAppContext) {
    let s = ada(synced());
    let own = &s.profile.devices[0];
    let laptop = &s.profile.devices[1];
    let kiosk = &s.profile.devices[2];
    assert_eq!(meta_of(own, NOW).seen, "Active now · d3d3d3");
    assert_eq!(meta_of(laptop, NOW).seen, "Active yesterday · 8b8b8b");
    assert_eq!(meta_of(kiosk, NOW).seen, "Active 3 weeks ago · 5c5c5c");

    let (_view, vcx, _test) = open(cx, s);
    assert_eq!(
        description_of(vcx, "Group", &own_row()).as_deref(),
        Some("Active now · d3d3d3"),
        "this device's meta line"
    );
    assert_eq!(
        description_of(vcx, "Group", "Ada's laptop").as_deref(),
        Some("Active yesterday · 8b8b8b")
    );
    // A state follows the activity, so the line still starts with a capital.
    let kiosk_meta = description_of(vcx, "Group", &kiosk_row()).expect("the kiosk's meta line");
    assert_eq!(
        kiosk_meta,
        format!("Active 3 weeks ago · 5c5c5c · {}", t("devices.unlisted"))
    );
}

/// README §6: the unlisted-device confirm's cancel reads "Cancel" (was "Keep editing"); its confirm stays Remove.
#[gpui::test]
fn unlisted_confirm_cancel_reads_cancel(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ada(synced()));
    let kiosk = node_bounds(vcx, "Button", "Rename Unnamed device");
    click_beside(vcx, t("devices.revoke"), kiosk);
    let tree = tree_now(vcx);
    assert!(
        tree.find("Dialog", t("devices.removeUnlistedTitle"))
            .is_some()
            || tree
                .find("AlertDialog", t("devices.removeUnlistedTitle"))
                .is_some()
    );
    assert!(tree.find("Button", "Cancel").is_some(), "Cancel");
    assert!(
        tree.find("Button", "Keep editing").is_none(),
        "no Keep editing"
    );
    click_node(vcx, "Button", "Cancel");
    let tree = tree_now(vcx);
    assert!(
        tree.find("Dialog", t("devices.removeUnlistedTitle"))
            .is_none()
    );
    assert!(
        tree.find("AlertDialog", t("devices.removeUnlistedTitle"))
            .is_none()
    );
}

/// Tab reaches "Rename Ulmtop"; Enter opens the dialog with the focus in its field; a new name and Enter send
/// `client.devices().rename(id, label)` (ruling F20), the same call the context menu's Rename sends.
#[gpui::test]
fn rename_reachable_by_keyboard(cx: &mut TestAppContext) {
    let (vcx, test) = open_in_host(cx, ada(synced()));
    let walked = tab_to(vcx, "Rename Ulmtop");
    assert_eq!(
        walked.last().map(String::as_str),
        Some("Rename Ulmtop"),
        "{walked:?}"
    );
    press(vcx, "enter");
    assert_eq!(
        focused(vcx),
        Some(("TextInput".to_owned(), t("devices.renameLabel").to_owned())),
        "the focus is in the name field"
    );
    vcx.simulate_keystrokes("secondary-a");
    vcx.simulate_input("Desk");
    vcx.run_until_parked();
    press(vcx, "enter");
    assert_eq!(
        renames(&test),
        vec![ProfileCall::RenameDevice(OWN, Some("Desk".into()))]
    );
    assert!(
        tree_now(vcx)
            .find("Dialog", t("devices.renameTitle"))
            .is_none(),
        "saved and closed"
    );

    // The context menu's Rename: the same call.
    let row = node_bounds(vcx, "Group", &own_row());
    right_click(vcx, row);
    click_node(vcx, "MenuItem", t("devices.rename"));
    vcx.simulate_keystrokes("secondary-a");
    vcx.simulate_input("Desk");
    vcx.run_until_parked();
    press(vcx, "enter");
    let calls = renames(&test);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0], calls[1], "the menu sends the same rename");
}

/// README §5: the Sync row says "Sync" with an On or Off tag; the status sentence is its hint. Its button runs the same
/// call as before: Sync now, or (while off) the recovery-key dialog that turns it on.
#[gpui::test]
fn sync_row_has_tag_and_hint_and_toggles_the_same_call(cx: &mut TestAppContext) {
    assert_eq!(
        tag_of(&SyncState {
            status: synced(),
            checked: true
        }),
        ("On", TagTone::Ok)
    );
    assert_eq!(
        tag_of(&SyncState {
            status: SyncStatus::Off,
            checked: true
        }),
        ("Off", TagTone::Neutral)
    );

    let (_view, vcx, test) = open(cx, ada(synced()));
    let tree = tree_now(vcx);
    assert!(
        tree.find("Label", t("settingsRedesign.sync.label"))
            .is_some(),
        "the Sync row"
    );
    // The hint is the row's description (after its tag, when the row says the tag first).
    let hint = description_of(vcx, "Label", t("settingsRedesign.sync.label")).unwrap_or_default();
    assert!(
        hint.ends_with(&format!("Synced 2 minutes ago. {}", t("sync.intro"))),
        "the status sentence is the hint: {hint:?}"
    );
    click_node(vcx, "Button", t("sync.now"));
    assert_eq!(*test.calls.borrow(), vec![ProfileCall::SyncNow]);

    let (_view, vcx, test) = open(cx, ada(SyncStatus::Off));
    // Off: the hint is offHint alone and the tag reads Off (said before the hint where the row says its tag).
    let (tag, _) = tag_of(&SyncState {
        status: SyncStatus::Off,
        checked: true,
    });
    assert_eq!(tag, "Off");
    let hint = description_of(vcx, "Label", t("settingsRedesign.sync.label")).unwrap_or_default();
    let tagged = format!("{tag}. ");
    assert_eq!(
        hint.strip_prefix(tagged.as_str()).unwrap_or(&hint),
        t("settingsRedesign.sync.offHint"),
        "{hint:?}"
    );
    click_node(vcx, "Button", t("sync.turnOn"));
    let tree = tree_now(vcx);
    assert!(
        tree.find("Dialog", t("sync.turnOn")).is_some(),
        "the recovery-key dialog"
    );
    assert!(test.calls.borrow().is_empty(), "the key is asked first");
    assert!(
        tree.find("Label", t("sync.archive")).is_none(),
        "no History backup while sync is off"
    );
}

/// README §5: History backup's usage is the row's value (at its right), the hint its sentence alone.
#[gpui::test]
fn history_backup_shows_usage_value(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ada(synced()));
    let tree = tree_now(vcx);
    let value = tree
        .find("Label", "2.0 MB of 100 MB used")
        .expect("the usage value")
        .bounds
        .expect("bounds");
    assert!(
        inside(value, bounds(vcx, "settings-row-sync-archive-row-control")),
        "in the control slot"
    );
    assert_eq!(
        description_of(vcx, "Label", t("sync.archive")).as_deref(),
        Some(t("sync.archiveIntro"))
    );
    // The footnote under the Sync card is unchanged.
    assert!(says(&tree_now(vcx), t("sync.perDevice")));
}

/// Ruling R6: `/settings/sync` opens Devices & sync scrolled to the Sync group, which holds the Sync row.
#[gpui::test]
fn old_sync_route_lands_on_sync_group(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(300.0)));
    vcx.run_until_parked();
    let (route, anchor) = Route::parse_with_anchor("/settings/sync");
    app.update_in(vcx, |a, window, cx| {
        a.open_route_at(&route, anchor, window, cx)
    });
    for _ in 0..6 {
        redraw(vcx);
    }
    assert_eq!(screen(&app, vcx), "settings");
    assert_eq!(
        user_host(&app, vcx).read_with(vcx, |h, _| h.section()),
        UserSection::Devices
    );
    let group = bounds(vcx, "settings-anchor-sync");
    let height = vcx.update(|window, _| window.viewport_size().height);
    assert!(
        group.top() >= gpui::px(0.0) && group.top() < height,
        "in view: {group:?}"
    );
    let heading = node_bounds(vcx, "Heading", t("settingsRedesign.devices.group.sync"));
    assert!(inside(heading, group), "the Sync group is the target");
}

// ---- states (README §9) ----

/// While the device list (not yet known) is read, a loading card says "Loading devices…"; this device's row (drawn from
/// the local identity, with its Sign out) stays. A read that failed shows "Could not load devices." with Try again,
/// which reads the list again; no code is said.
#[gpui::test]
fn devices_load_shows_skeleton_then_could_not_load_with_try_again(cx: &mut TestAppContext) {
    let mut state = ada(synced());
    state.profile.devices.clear();
    let (_host, vcx, _) = lone_user_host(cx, UserSection::Devices, state, None);
    let test = Rc::new(TestProfile::default());
    test.hold.set(true);
    {
        let test = test.clone();
        vcx.update(move |window, cx| {
            set_test_profile(window.window_handle().window_id(), test, cx)
        });
    }
    redraw(vcx);
    redraw(vcx);
    assert_eq!(reads(&test), 1, "the list is read on opening");
    // states.png, the "Loading" cell: three grey rows, each with a control's block at its end, and the line
    // "Loading devices…" drawn under the card.
    assert!(
        vcx.debug_bounds("devices-loading-row-2").is_some(),
        "three rows"
    );
    assert!(
        vcx.debug_bounds("devices-loading-row-3").is_none(),
        "only three"
    );
    let row = vcx.debug_bounds("devices-loading-row-0").expect("a row");
    let control = vcx
        .debug_bounds("devices-loading-control-0")
        .expect("the control's block");
    assert!(
        (f32::from(control.size.width) - 64.0).abs() < 0.5
            && (f32::from(control.size.height) - 26.0).abs() < 0.5,
        "64 x 26: {control:?}"
    );
    assert!(
        f32::from(control.origin.x) > f32::from(row.origin.x) + f32::from(row.size.width) / 2.0,
        "at the row's end"
    );
    let line = vcx
        .debug_bounds("devices-loading-line")
        .expect("the line is drawn");
    let card = vcx.debug_bounds("devices-loading-row-2").expect("last row");
    assert!(
        line.origin.y >= card.origin.y + card.size.height,
        "under the card"
    );
    let tree = tree_now(vcx);
    assert!(
        tree.find("Status", t("settingsRedesign.state.loading.devices"))
            .is_some(),
        "the loading card"
    );
    assert!(
        tree.find("Button", t("workspace.signOut")).is_some(),
        "this device and its Sign out stay"
    );

    // The read is refused.
    let held: Vec<_> = test.held.borrow_mut().drain(..).collect();
    for tx in held {
        let _ = tx.send(Err(dilla_client::ClientError::Sync("E_NETWORK".into())));
    }
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(
        tree.find("Status", t("settingsRedesign.state.loading.devices"))
            .is_none(),
        "loading is over"
    );
    assert!(
        tree.find("Alert", t("settingsRedesign.state.couldNotLoad.devices"))
            .is_some(),
        "Could not load devices."
    );
    assert!(!says_a_code(vcx), "no E_ code is said");
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "the failed state");

    // Try again reads the list again; this time it is read.
    test.hold.set(false);
    click_node(vcx, "Button", t("settingsRedesign.state.retry"));
    redraw(vcx);
    assert_eq!(reads(&test), 2, "Try again reads it again");
    let tree = tree_now(vcx);
    assert!(
        tree.find("Alert", t("settingsRedesign.state.couldNotLoad.devices"))
            .is_none(),
        "a good read clears it"
    );
    assert!(
        tree.find("Status", t("settingsRedesign.state.loading.devices"))
            .is_none()
    );
}

// ---- accessibility ----

/// The section keeps `Tree::lint` clean (with the rename and unlisted dialogs open too), and Tab walks each device
/// row's stops in visual order: the row (its menu), Rename, then its action.
#[gpui::test]
fn devices_a11y_lint_clean(cx: &mut TestAppContext) {
    let (vcx, _test) = open_in_host(cx, ada(synced()));
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "the section");
    let reached = tab_to(vcx, &own_row());
    let mut walk = vec![reached.last().cloned().unwrap_or_default()];
    for _ in 0..6 {
        press(vcx, "tab");
        walk.push(focused(vcx).map(|(_, n)| n).unwrap_or_default());
    }
    assert_eq!(
        walk,
        [
            own_row(),
            "Rename Ulmtop".to_owned(),
            t("workspace.signOut").to_owned(),
            "Ada's laptop".to_owned(),
            "Rename Ada's laptop".to_owned(),
            t("devices.revoke").to_owned(),
            kiosk_row(),
        ]
    );
    click_node(vcx, "Button", "Rename Ulmtop");
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "the rename dialog");
    press(vcx, "escape");
    let kiosk = node_bounds(vcx, "Button", "Rename Unnamed device");
    click_beside(vcx, t("devices.revoke"), kiosk);
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "the unlisted confirm");
}

// ---- the recovery data on the instance is not this account's (BACKUPS-RECOVERY-04) ----

/// `state` once a ready found a root object this account did not seal, on the instance "home".
fn mismatched(mut state: AppState) -> AppState {
    state.profile.root_mismatch = true;
    state.diagnostics.instance_name = Some("home".into());
    state
}

fn mismatch_line() -> String {
    tf("devices.rootMismatch", &[("instance", "home")])
}

/// Devices & sync says it first, under its head and over the devices, naming the instance; and says nothing once the
/// roots match again.
#[gpui::test]
fn devices_says_first_that_the_recovery_data_is_not_this_accounts(cx: &mut TestAppContext) {
    let (view, vcx, _test) = open(cx, mismatched(ada(synced())));
    let tree = tree_now(vcx);
    assert!(
        tree.find("Alert", &mismatch_line()).is_some(),
        "an alert with the instance's name"
    );
    let notice = bounds(vcx, "settings-banner-devices-root-mismatch");
    assert!(notice.bottom() <= bounds(vcx, "devices-group-this").top());

    view.update(vcx, |v, cx| {
        let ctx = dilla_desktop::slots::SlotCx {
            state: std::sync::Arc::new(ada(synced())),
            ..dilla_desktop::slots::SlotCx::default()
        };
        v.show(UserSection::Devices, ctx, cx);
    });
    redraw(vcx);
    assert!(!says(&tree_now(vcx), &mismatch_line()));
    assert!(
        vcx.debug_bounds("settings-banner-devices-root-mismatch")
            .is_none()
    );
}

/// Over the conversation the shell says the same, whole (in a narrow window it wraps, never cut at the edge), with no way to
/// dismiss it; its action opens Devices & sync.
#[gpui::test]
fn the_shell_says_that_the_recovery_data_is_not_this_accounts(cx: &mut TestAppContext) {
    let (_app, vcx) = shell_app_with(cx, mismatched);
    vcx.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(800.0)));
    redraw(vcx);
    let banner = bounds(vcx, "banner-root-mismatch");
    let text = bounds(vcx, "banner-root-mismatch-line-text");
    assert!(
        text.right() <= banner.right() && text.size.height > gpui::px(24.0),
        "{text:?} wraps inside {banner:?}"
    );
    let tree = tree_now(vcx);
    assert!(
        tree.find("Paragraph", &mismatch_line()).is_some(),
        "a reader's cursor reads it"
    );
    assert!(tree.find("Button", t("shell.banner.dismiss")).is_none());
    click_node(vcx, "Button", t("privacy.ownAction"));
    redraw(vcx);
    assert!(says(&tree_now(vcx), &mismatch_line()), "Devices & sync");
}

/// A screen reader hears it once, at once, when the roots stop matching: not on the next ready with the same state, and
/// again only after they matched in between. The banner is no alert, and the line is out of the tree soon after it is
/// said: the shell is a cached view, whose nodes come and go with the frames that reuse it.
#[gpui::test]
fn the_shell_reads_the_recovery_data_warning_out_once(cx: &mut TestAppContext) {
    use gpui::accesskit::Role;
    let (app, vcx) = shell_app_with(cx, |s| s);
    let shell = app.read_with(vcx, |a, _| a.shell()).expect("the shell");
    let matching = shell.read_with(vcx, |s, _| s.slot_cx().state);
    let wrong = mismatched(AppState::clone(&matching));
    let ready = |vcx: &mut VisualTestContext, state: &AppState| {
        let state = std::sync::Arc::new(state.clone());
        shell.update(vcx, |s, cx| s.set_state(state, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| dilla_desktop_ui::a11y::announcement_seq(window, cx))
    };
    // The last frame the app drew by itself: a refresh here would hide a line that never reaches the tree.
    let lines = |vcx: &mut VisualTestContext| {
        let tree = vcx.update(|window, _| window.a11y_tree_update());
        tree.expect("accessibility is on")
            .nodes
            .iter()
            .filter(|(_, n)| n.role() != Role::Paragraph && n.label() == Some(&mismatch_line()))
            .map(|(_, n)| (n.role(), n.value().map(str::to_owned)))
            .collect::<Vec<_>>()
    };
    tree_now(vcx);
    let before = ready(vcx, &matching);

    let said = ready(vcx, &wrong);
    assert_ne!(said, before, "read out as the state turns on");
    assert_eq!(
        lines(vcx),
        [(Role::Status, Some(mismatch_line()))],
        "by the window's live region alone"
    );
    let at_once =
        vcx.update(|window, cx| dilla_desktop_ui::a11y::last_announcement_assertive(window, cx));
    assert_eq!(at_once, Some(true));
    assert_eq!(ready(vcx, &wrong), said, "the same state says nothing");

    let gone = Duration::from_millis(dilla_desktop_ui::a11y::READ_ONCE_MS + 100);
    vcx.executor().advance_clock(gone);
    vcx.run_until_parked();
    assert_eq!(lines(vcx), [], "nothing is left to be read again");
    assert_eq!(ready(vcx, &wrong), None, "nor posted again");

    assert_eq!(ready(vcx, &matching), None);
    assert!(ready(vcx, &wrong) > said, "a new mismatch is said again");
}

/// The live region is in every frame, whichever part of the window it draws again: a line that left the tree and came back
/// would be read out twice.
#[gpui::test]
fn an_announcement_stays_in_the_tree_whichever_part_draws(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app_with(cx, |s| s);
    tree_now(vcx);
    vcx.update(|window, cx| dilla_desktop_ui::a11y::announce("Copied", window, cx));
    vcx.run_until_parked();
    let (body, top) = vcx.update(|_, cx| app.read(cx).parts_for_tests());
    for part in [body, top, body] {
        vcx.update(|_, cx| cx.notify(part));
        vcx.run_until_parked();
        let tree = vcx.update(|window, _| window.a11y_tree_update());
        let nodes = tree.expect("accessibility is on").nodes;
        let said = nodes.iter().filter(|(_, n)| n.label() == Some("Copied"));
        assert_eq!(said.count(), 1);
    }
}

/// Nothing over the conversation while the roots match.
#[gpui::test]
fn the_shell_says_nothing_while_the_roots_match(cx: &mut TestAppContext) {
    let (_app, vcx) = shell_app_with(cx, |s| s);
    assert!(vcx.debug_bounds("banner-root-mismatch").is_none());
}
