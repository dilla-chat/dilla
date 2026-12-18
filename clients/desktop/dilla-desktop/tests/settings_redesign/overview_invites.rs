//! Task 14: Overview, Invites and Ownership / Leave server on the redesign's rows (README §4 to §7). Overview is two
//! groups (Identity, Voice) with no Leave row; its Inactive timeout ("1 min" to "1 hour") is part of the Overview draft
//! (ruling R4) and its icon saves at once outside it. Invites makes a link from one group and lists the active ones under
//! "Active links — n", with an empty state; Revoke asks first (danger, focus on Cancel). The owner's Ownership and
//! everyone else's Leave server are a Danger zone; Delete and Hand over keep their type-the-name confirms, Leave its own.

use std::rc::Rc;

use dilla_client::state::server_admin::{AfkSettings, Invite, InviteId};
use dilla_client::state::{AppState, Member, UserId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::picture_flow::{self, Op, TestPictures};
use dilla_desktop::screens::server_settings::ServerSettingsView;
use dilla_desktop::screens::server_settings::seam::{AdminCall, TestAdmin};
use dilla_desktop::strings::t;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::frame_app::{
    click_selector, focused, lone_server_view, press, redraw, server_with, type_into,
};
use crate::support::{COMMUNITY, centre_of, click_node, says, tree_now};

// ---- helpers ----

const ME: UserId = UserId([9; 16]);
const ADA: UserId = UserId([5; 16]);

fn member(user: UserId, name: &str) -> Member {
    Member {
        user_id: user,
        username: name.to_lowercase(),
        display: name.into(),
        kind: 0,
        role_ids: Vec::new(),
        status_msg: String::new(),
        bio: String::new(),
    }
}

/// Midgard, where the viewer holds `owner`'s access (owner: every permission; else a plain member), the AFK timeout read
/// as 5 minutes, the members read (the viewer and Ada) and `invites` live.
fn midgard(owner: bool, invites: Vec<Invite>) -> AppState {
    let access = dilla_client::features::roles::rank::access_of(0, 0, owner);
    let mut s = server_with(access);
    if owner {
        s.communities[0].owner = ME;
    }
    s.server_admin.afk.insert(
        COMMUNITY,
        AfkSettings {
            channel: None,
            timeout_seconds: 300,
        },
    );
    s.members
        .insert(COMMUNITY, vec![member(ME, "Viewer"), member(ADA, "Ada")]);
    s.server_admin.invites.insert(COMMUNITY, invites);
    s.server_admin.host = "midgard.example".into();
    s
}

fn invite(n: u8) -> Invite {
    Invite {
        id: InviteId([n; 16]),
        created_by: Some(ME),
        max_uses: 10,
        uses: 3,
        created: 1_799_000_000,
        expires: 0,
    }
}

/// The server settings on `section` over `state`, their server admin calls recorded instead of sent.
fn open(
    cx: &mut TestAppContext,
    section: ServerSection,
    state: AppState,
) -> (
    Entity<ServerSettingsView>,
    &mut VisualTestContext,
    Rc<TestAdmin>,
) {
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(section), state);
    let test = Rc::new(TestAdmin::default());
    let body = view.read_with(vcx, |v, _| v.body());
    {
        let test = test.clone();
        body.update(vcx, move |b, _| b.set_test_admin(test));
    }
    redraw(vcx);
    (view, vcx, test)
}

/// The node named `name` of `role` inside an open dialog (a modal ancestor; the dialog is drawn last).
fn click_in_dialog(vcx: &mut VisualTestContext, role: &str, name: &str) {
    let tree = tree_now(vcx);
    let node = tree
        .nodes
        .iter()
        .rev()
        .find(|n| {
            n.role == role && n.name() == Some(name) && tree.ancestors(n.id).iter().any(|a| a.modal)
        })
        .unwrap_or_else(|| panic!("a {role} named {name:?} in a dialog"));
    let (x, y) = centre_of(node);
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
}

/// Whether some node's label or description (a row's hint) is `text`.
fn described(vcx: &mut VisualTestContext, text: &str) -> bool {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .any(|(_, n)| n.description() == Some(text) || n.label() == Some(text))
    })
}

fn names_of(vcx: &mut VisualTestContext, role: &str) -> Vec<String> {
    tree_now(vcx)
        .by_role(role)
        .filter_map(|n| n.name().map(str::to_owned))
        .collect()
}

// ---- Overview ----

/// Overview is Identity (Server icon, Server name) and Voice (Inactive timeout, "1 min" to "1 hour"); Leave left it.
#[gpui::test]
fn overview_groups_and_no_leave_row(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ServerSection::Overview, midgard(true, Vec::new()));
    assert!(
        vcx.debug_bounds("settings-heading-overview-identity")
            .is_some()
    );
    assert!(
        vcx.debug_bounds("settings-heading-overview-voice")
            .is_some()
    );
    let identity = vcx
        .debug_bounds("settings-heading-overview-identity")
        .unwrap();
    let voice = vcx.debug_bounds("settings-heading-overview-voice").unwrap();
    assert!(identity.top() < voice.top(), "Identity, then Voice");
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.overview.intro")));
    assert!(says(&tree, t("avatar.icon.label")));
    assert!(described(vcx, t("settingsRedesign.overview.iconHint")));
    let options = names_of(vcx, "RadioButton");
    for label in ["1 min", "5 min", "15 min", "30 min", "1 hour"] {
        assert!(options.iter().any(|o| o == label), "{label} in {options:?}");
    }
    let tree = tree_now(vcx);
    assert!(!says(&tree, t("admin.overview.leave")), "no Leave row");
    assert!(!tree.has("Button", t("admin.leave.confirm")));
    assert!(vcx.debug_bounds("server-settings-leave").is_none());
}

/// Ruling R4: the Inactive timeout is part of the Overview draft. A change shows the draft bar and sends nothing; Reset
/// puts it back; Save sends the AFK field as it did (seconds), and only it.
#[gpui::test]
fn inactive_timeout_is_in_the_overview_draft(cx: &mut TestAppContext) {
    let (view, vcx, test) = open(cx, ServerSection::Overview, midgard(true, Vec::new()));
    let ws = view.read_with(vcx, |v, _| v.workspace());
    click_node(vcx, "RadioButton", "15 min");
    redraw(vcx);
    assert!(ws.borrow().flags().is_some_and(|f| f.dirty && f.can_save));
    assert!(tree_now(vcx).has("Status", "Unsaved changes"));
    assert!(
        test.calls.borrow().is_empty(),
        "a choice here waits for Save"
    );

    click_node(vcx, "Button", "Reset");
    redraw(vcx);
    let body = view.read_with(vcx, |v, _| v.body());
    assert_eq!(body.read_with(vcx, |b, _| b.overview.borrow().timeout), 300);
    assert!(ws.borrow().flags().is_none_or(|f| !f.dirty));

    click_node(vcx, "RadioButton", "1 hour");
    click_node(vcx, "Button", "Save");
    redraw(vcx);
    assert_eq!(*test.calls.borrow(), vec![AdminCall::SetAfk(3600)]);
    assert!(ws.borrow().flags().is_some_and(|f| !f.dirty && !f.busy));
}

/// The icon saves at once through the crop dialog: no draft, no admin call.
#[gpui::test]
fn server_icon_saves_at_once_outside_the_draft(cx: &mut TestAppContext) {
    let (view, vcx, test) = open(cx, ServerSection::Overview, midgard(true, Vec::new()));
    let ws = view.read_with(vcx, |v, _| v.workspace());
    // The icon leads the row; Change is at its right.
    let drop = vcx.debug_bounds("server-icon-drop").expect("the icon");
    let change = vcx.debug_bounds("server-icon-change").expect("Change");
    assert!(drop.right() < change.left());

    let dir = std::env::temp_dir().join(format!("dilla-t14-icon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("icon.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([90, 160, 230, 255]))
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
    click_selector(vcx, "server-icon-change");
    click_selector(vcx, "crop-save");
    redraw(vcx);
    assert!(
        matches!(pictures.ops.borrow().as_slice(), [Op::SetIcon { .. }]),
        "saved at once"
    );
    assert!(ws.borrow().flags().is_none_or(|f| !f.dirty && !f.busy));
    assert!(test.calls.borrow().is_empty(), "no admin call");
}

// ---- Invites ----

/// "Active links — n" counts the links; with none, the empty state; the note is under the heading.
#[gpui::test]
fn invites_active_heading_counts_and_empty_state(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ServerSection::Invites, midgard(true, Vec::new()));
    let tree = tree_now(vcx);
    assert!(says(&tree, "Active links — 0"), "the count");
    assert!(says(&tree, t("settingsRedesign.invites.empty")));
    assert!(says(&tree, t("settingsRedesign.invites.note")));
    assert!(says(&tree, t("settingsRedesign.invites.group.make")));
    assert!(tree.has("Button", t("serverSettings.invites.make")));

    let (_view, vcx, _test) = open(
        cx,
        ServerSection::Invites,
        midgard(true, vec![invite(1), invite(2)]),
    );
    let tree = tree_now(vcx);
    assert!(says(&tree, "Active links — 2"));
    assert!(!says(&tree, t("settingsRedesign.invites.empty")));
    assert_eq!(
        names_of(vcx, "Button")
            .iter()
            .filter(|n| n.starts_with("revoke the link by Viewer"))
            .count(),
        2,
        "each Revoke is named for its link"
    );
}

/// Each link is a standard row: the masked link, one hint line ("3 of 10 uses · expires in 6 days · made by Ada"),
/// Revoke at its right, named for the link.
#[gpui::test]
fn invite_rows_say_uses_expiry_and_maker(cx: &mut TestAppContext) {
    // The test views' fixed clock.
    let now = 1_800_000_000;
    let limited = Invite {
        created_by: Some(ADA),
        expires: now + 6 * 86_400 + 60,
        ..invite(1)
    };
    let open_ended = Invite {
        max_uses: 0,
        uses: 4,
        ..invite(2)
    };
    let (_view, vcx, _test) = open(
        cx,
        ServerSection::Invites,
        midgard(true, vec![limited, open_ended]),
    );
    assert!(described(
        vcx,
        "3 of 10 uses · expires in 6 days · made by Ada"
    ));
    assert!(described(
        vcx,
        "4 uses, no limit · never expires · made by Viewer"
    ));
    let tree = tree_now(vcx);
    assert!(tree.has("Button", "revoke the link by Ada that expires in 6 days"));
    assert!(tree.has("Button", "revoke the link by Viewer that expires never"));
    // A standard row, not Tight: taller than 46.
    let row = tree
        .find("Button", "revoke the link by Ada that expires in 6 days")
        .and_then(|b| {
            tree.ancestors(b.id)
                .into_iter()
                .find(|a| a.bounds.is_some_and(|r| r[2] > 300.0))
                .and_then(|a| a.bounds)
        })
        .expect("the row");
    assert!(row[3] >= 57.5, "a standard row: {row:?}");
}

/// While the members (who made each link) or the links are unread, the group shows a skeleton, not "— 0" over the empty
/// state.
#[gpui::test]
fn invites_wait_for_members_and_links(cx: &mut TestAppContext) {
    let mut unread_members = midgard(true, vec![invite(1)]);
    unread_members.members.remove(&COMMUNITY);
    let mut unread_links = midgard(true, Vec::new());
    unread_links.server_admin.invites.remove(&COMMUNITY);
    for state in [unread_members, unread_links] {
        let (_view, vcx, _test) = open(cx, ServerSection::Invites, state);
        let tree = tree_now(vcx);
        assert!(
            !tree
                .nodes
                .iter()
                .any(|n| n.name().is_some_and(|l| l.starts_with("Active links —")))
        );
        assert!(!says(&tree, t("settingsRedesign.invites.empty")));
        assert!(described(vcx, t("settingsRedesign.state.loading.invites")));
        assert!(says(
            &tree_now(vcx),
            t("settingsRedesign.invites.group.active")
        ));
    }
}

/// README §7: Revoke asks first. The confirm is danger, its focus starts on Cancel, its copy is the new one; Cancel
/// sends nothing and Revoke sends the revoke.
#[gpui::test]
fn revoke_asks_first_danger_with_focus_on_cancel(cx: &mut TestAppContext) {
    let (_view, vcx, test) = open(cx, ServerSection::Invites, midgard(true, vec![invite(1)]));
    let revoke = "revoke the link by Viewer that expires never";
    click_node(vcx, "Button", revoke);
    redraw(vcx);
    assert!(test.calls.borrow().is_empty(), "nothing sent yet");
    assert!(
        vcx.debug_bounds("confirm-tone-revoke-dialog-danger")
            .is_some(),
        "the confirm is danger"
    );
    let tree = tree_now(vcx);
    assert!(says(&tree, "Revoke this invite link?"));
    assert_eq!(
        focused(vcx),
        Some(("Button".to_owned(), "Cancel".to_owned())),
        "focus starts on Cancel"
    );
    click_in_dialog(vcx, "Button", "Cancel");
    redraw(vcx);
    assert!(test.calls.borrow().is_empty(), "Cancel sends nothing");
    assert!(!says(&tree_now(vcx), "Revoke this invite link?"));

    click_node(vcx, "Button", revoke);
    redraw(vcx);
    assert!(
        says(&tree_now(vcx), "Revoke this invite link?"),
        "asks again"
    );
    click_in_dialog(vcx, "Button", "Revoke");
    redraw(vcx);
    assert_eq!(
        *test.calls.borrow(),
        vec![AdminCall::RevokeInvite(InviteId([1; 16]))]
    );
    assert!(!says(&tree_now(vcx), "Revoke this invite link?"));
}

// ---- Danger zone ----

/// The owner's Ownership: a Danger zone with Hand over and Delete, each button red-bordered in its row.
#[gpui::test]
fn owner_sees_ownership_danger_zone(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ServerSection::Danger, midgard(true, Vec::new()));
    let tree = tree_now(vcx);
    assert!(says(&tree, "Ownership"));
    assert!(says(&tree, "Danger zone"));
    assert!(says(
        &tree,
        "You own Midgard, so you cannot leave it. Hand it to another member or delete it."
    ));
    assert!(says(&tree, "Hand over server"));
    assert!(tree.has("Button", "Hand over"));
    assert!(tree.has("Button", "Delete server"));
    assert!(!tree.has("Button", "Leave server"));
}

/// With nobody else in the server, Hand over is shown but off, with its reason.
#[gpui::test]
fn hand_over_is_off_with_its_reason_when_alone(cx: &mut TestAppContext) {
    let mut alone = midgard(true, Vec::new());
    alone.members.insert(COMMUNITY, vec![member(ME, "Viewer")]);
    let (_view, vcx, _test) = open(cx, ServerSection::Danger, alone);
    let tree = tree_now(vcx);
    let hand = tree
        .find("Button", "Hand over")
        .expect("Hand over is shown");
    assert!(hand.disabled, "and off");
    assert!(described(vcx, t("admin.transfer.none")));
}

/// Everyone else's Leave server: a Danger zone with "Leave {server}" and its button.
#[gpui::test]
fn member_sees_leave_server_danger_zone(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ServerSection::Danger, midgard(false, Vec::new()));
    let tree = tree_now(vcx);
    assert!(says(&tree, "Danger zone"));
    assert!(says(&tree, "Leave Midgard"));
    assert!(described(vcx, t("settingsRedesign.danger.leaveHint")));
    assert!(tree.has("Button", "Leave server"));
    assert!(!tree.has("Button", "Delete server"));
    assert!(!tree.has("Button", "Hand over"));
}

/// The Danger zone's card is edged in `danger-border` (its marker says so), for the owner and for a member; other
/// sections' cards are not.
#[gpui::test]
fn danger_card_has_danger_border(cx: &mut TestAppContext) {
    for owner in [true, false] {
        let (_view, vcx, _test) = open(cx, ServerSection::Danger, midgard(owner, Vec::new()));
        assert!(
            vcx.debug_bounds("settings-danger-edge-danger-zone-card-0")
                .is_some(),
            "owner {owner}: the danger card"
        );
        // The Overview's cards are not danger cards.
        let (_view, vcx, _test) = open(cx, ServerSection::Overview, midgard(owner, Vec::new()));
        assert!(
            vcx.debug_bounds("settings-danger-edge-overview-voice-card-0")
                .is_none()
        );
    }
}

/// Delete and Hand over keep their type-the-name confirms (Delete sends only once the name matches); Leave keeps its
/// confirm.
#[gpui::test]
fn leave_and_delete_keep_today_confirms(cx: &mut TestAppContext) {
    let (_view, vcx, test) = open(cx, ServerSection::Danger, midgard(true, Vec::new()));
    click_node(vcx, "Button", "Delete server");
    redraw(vcx);
    assert!(says(&tree_now(vcx), "Delete Midgard?"));
    assert!(
        vcx.debug_bounds("confirm-tone-delete-server-dialog-danger")
            .is_some()
    );
    click_in_dialog(vcx, "Button", t("admin.delete.confirm"));
    assert!(
        test.calls.borrow().is_empty(),
        "no name typed, nothing sent"
    );
    // The field has the focus as the confirm opens (README §7 rule 3). A wrong name keeps the confirm off.
    vcx.simulate_input("Midgrad");
    vcx.run_until_parked();
    let confirm_off = |vcx: &mut VisualTestContext| {
        let tree = tree_now(vcx);
        tree.nodes
            .iter()
            .rev()
            .find(|n| n.role == "Button" && n.name() == Some(t("admin.delete.confirm")))
            .expect("the confirm")
            .disabled
    };
    assert!(confirm_off(vcx), "a wrong name keeps confirm off");
    click_in_dialog(vcx, "Button", t("admin.delete.confirm"));
    assert!(test.calls.borrow().is_empty(), "a wrong name sends nothing");
    for _ in 0.."Midgrad".len() {
        press(vcx, "backspace");
    }
    vcx.simulate_input("Midgard");
    vcx.run_until_parked();
    click_in_dialog(vcx, "Button", t("admin.delete.confirm"));
    redraw(vcx);
    assert_eq!(*test.calls.borrow(), vec![AdminCall::DeleteServer]);

    let (_view, vcx, test) = open(cx, ServerSection::Danger, midgard(true, Vec::new()));
    click_node(vcx, "Button", "Hand over");
    redraw(vcx);
    assert!(says(&tree_now(vcx), "Hand Midgard to another member"));
    assert!(
        vcx.debug_bounds("confirm-tone-transfer-dialog-danger")
            .is_some()
    );
    vcx.simulate_input("Midgard");
    vcx.run_until_parked();
    click_in_dialog(vcx, "Button", t("admin.transfer.confirm"));
    redraw(vcx);
    assert_eq!(*test.calls.borrow(), vec![AdminCall::Transfer(ADA)]);

    let (_view, vcx, test) = open(cx, ServerSection::Danger, midgard(false, Vec::new()));
    click_node(vcx, "Button", "Leave server");
    redraw(vcx);
    assert!(says(&tree_now(vcx), "Leave Midgard?"));
    assert!(
        vcx.debug_bounds("confirm-tone-leave-dialog-danger")
            .is_some()
    );
    assert!(test.calls.borrow().is_empty());
    click_in_dialog(vcx, "Button", t("admin.leave.confirm"));
    redraw(vcx);
    assert_eq!(*test.calls.borrow(), vec![AdminCall::Leave]);
}

// ---- accessibility ----

/// The three sections keep `Tree::lint` clean, and Tab walks them in visual order.
#[gpui::test]
fn overview_invites_a11y_lint_clean(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, ServerSection::Overview, midgard(true, Vec::new()));
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Overview");
    // From the name: back to Change, then the name, then the timeout's chosen option.
    type_into(vcx, t("admin.overview.name"), "");
    press(vcx, "shift-tab");
    let mut walk = vec![focused(vcx).map(|(_, n)| n).unwrap_or_default()];
    for _ in 0..2 {
        press(vcx, "tab");
        walk.push(focused(vcx).map(|(_, n)| n).unwrap_or_default());
    }
    assert_eq!(
        walk,
        [t("avatar.change"), t("admin.overview.name"), "5 min"]
    );

    let (_view, vcx, _test) = open(cx, ServerSection::Invites, midgard(true, vec![invite(1)]));
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Invites");
    click_node(vcx, "RadioButton", "1 day");
    let mut walk = vec![focused(vcx).map(|(_, n)| n).unwrap_or_default()];
    for _ in 0..2 {
        press(vcx, "tab");
        walk.push(focused(vcx).map(|(_, n)| n).unwrap_or_default());
    }
    assert_eq!(walk.len(), 3);
    assert_eq!(walk[0], "1 day");
    assert_eq!(walk[1], "10", "then the chosen use limit");
    assert_eq!(walk[2], t("serverSettings.invites.make"));
    press(vcx, "tab");
    assert_eq!(
        focused(vcx).map(|(_, n)| n).as_deref(),
        Some("revoke the link by Viewer that expires never")
    );

    for owner in [true, false] {
        let (_view, vcx, _test) = open(cx, ServerSection::Danger, midgard(owner, Vec::new()));
        assert_eq!(
            tree_now(vcx).lint(),
            Vec::new(),
            "Danger zone, owner {owner}"
        );
    }
}
