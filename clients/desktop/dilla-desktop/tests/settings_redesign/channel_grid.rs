//! Moderation, task 2.1: the permission grid of a channel says when a choice does nothing. The rights a channel can only
//! take away offer no Allow, the one it never changes leads to Roles, a stored choice without effect is flagged and stays
//! until it is cleared, a locked row gives its reason, and the rights of the other kind of channel are folded.

use std::rc::Rc;

use dilla_client::features::roles::rank;
use dilla_client::features::server_admin::{PERM_GROUPS, channel_grid_bits, perm};
use dilla_client::state::roles::OverwriteSummary;
use dilla_client::state::server_admin::AdminRole;
use dilla_client::state::{AppState, UserId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::server_settings::seam::{AdminCall, TestAdmin};
use dilla_desktop::screens::server_settings::{Body, ServerSettingsView};
use dilla_desktop::strings::{t, tf};
use dilla_parity::a11y::Node;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::channels_emoji::{body_of, channel, click_in_dialog, described, fixture, open};
use crate::frame_app::{focused, press, redraw};
use crate::support::{says, tree_now};

pub(crate) const CREW: [u8; 16] = [0xc1; 16];
const MODS: [u8; 16] = [0xc2; 16];

/// A role "crew" under a role "mods", and crew's entry in the channel `name`.
pub(crate) fn crew_in(state: &mut AppState, name: &str, allow: u32, deny: u32) {
    let community = state.communities[0].id;
    let id = channel(state, name);
    let roles = state.server_admin.roles.entry(community).or_default();
    for (id, name, position) in [(CREW, "crew", 1), (MODS, "mods", 5)] {
        roles.push(AdminRole {
            id,
            name: name.into(),
            position,
            allow: 0,
            deny: 0,
        });
    }
    state
        .roles
        .overwrites
        .entry(community)
        .or_default()
        .entry(id)
        .or_default()
        .push(OverwriteSummary {
            kind: 0,
            target_id: CREW,
            allow,
            deny,
        });
}

/// The viewer is no longer the owner but holds "mods", with every right but `lacks`.
pub(crate) fn viewer_lacks(state: &mut AppState, lacks: u32) {
    let community = state.communities[0].id;
    let me = state.account.user_id.unwrap();
    let everyone = state.roles.access_of(community).everyone_id;
    let other: UserId = state.members[&community]
        .iter()
        .map(|m| m.user_id)
        .find(|u| *u != me)
        .unwrap();
    state.communities[0].owner = other;
    let mine = perm::ALL & !perm::ADMINISTRATOR & !lacks;
    for role in state.server_admin.roles.get_mut(&community).unwrap() {
        role.allow = if role.id == MODS {
            mine
        } else {
            perm::VIEW_CHANNEL
        };
    }
    for m in state.members.get_mut(&community).unwrap() {
        m.role_ids = if m.user_id == me { vec![MODS] } else { vec![] };
    }
    let mut access = rank::access_of(u64::from(mine), 5, false);
    access.everyone_id = everyone;
    state.roles.access.insert(community, access);
}

/// The channel's dialog with crew's grid open, tall enough to draw all of it.
pub(crate) fn grid<'a>(
    cx: &'a mut TestAppContext,
    world: &str,
    name: &str,
    edit: impl FnOnce(&mut AppState),
) -> (
    Entity<ServerSettingsView>,
    Entity<Body>,
    &'a mut VisualTestContext,
    Rc<TestAdmin>,
) {
    let (view, vcx, test, state) = open(cx, world, ServerSection::Channels, edit);
    let body = body_of(&view, vcx);
    let id = channel(&state, name);
    vcx.update(|window, cx| body.update(cx, |b, cx| b.open_edit(id, window, cx)));
    vcx.simulate_resize(gpui::size(gpui::px(1440.0), gpui::px(3000.0)));
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("chperm.advanced"));
    redraw(vcx);
    click_in_dialog(vcx, "Button", "crew");
    redraw(vcx);
    (view, body, vcx, test)
}

/// The Lounge, a voice channel, with crew's stored choices.
fn lounge(
    cx: &mut TestAppContext,
    allow: u32,
    deny: u32,
) -> (
    Entity<ServerSettingsView>,
    Entity<Body>,
    &mut VisualTestContext,
    Rc<TestAdmin>,
) {
    grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", allow, deny)
    })
}

/// The choices of the row called `right`, each with whether it is the chosen one.
pub(crate) fn choices(vcx: &mut VisualTestContext, right: &str) -> Vec<(String, bool)> {
    let suffix = format!(", {right}");
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == gpui::accesskit::Role::RadioButton)
            .filter_map(|(_, n)| {
                let choice = n.label()?.strip_suffix(&suffix)?.to_owned();
                Some((choice, n.toggled() == Some(gpui::accesskit::Toggled::True)))
            })
            .collect()
    })
}

fn chosen(of: &[(&str, bool)]) -> Vec<(String, bool)> {
    of.iter().map(|(c, on)| ((*c).to_owned(), *on)).collect()
}

pub(crate) fn node(vcx: &mut VisualTestContext, role: &str, name: &str) -> Option<Node> {
    tree_now(vcx)
        .nodes
        .into_iter()
        .find(|n| n.role == role && n.name() == Some(name))
}

pub(crate) fn has(vcx: &mut VisualTestContext, role: &str, name: &str) -> bool {
    node(vcx, role, name).is_some()
}

fn named(key: &str, name: &str) -> String {
    tf(key, &[("name", name)])
}

fn saved_masks(test: &TestAdmin) -> Vec<(u32, u32)> {
    test.calls
        .borrow()
        .iter()
        .filter_map(|c| match c {
            AdminCall::SaveChannel(_, draft) => Some(draft.entries.iter().map(|(_, masks)| *masks)),
            _ => None,
        })
        .flatten()
        .collect()
}

// ---- tests ----

/// g04: a channel can only take Mute members away.
#[gpui::test]
fn mute_members_offers_default_and_deny(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = lounge(cx, 0, 0);
    let mute = t("perm.mute");
    assert_eq!(
        choices(vcx, mute),
        chosen(&[("Default", true), ("Deny", false)])
    );
    assert!(has(
        vcx,
        "RadioGroup",
        &named("perm.channel.denyOnly.name", mute)
    ));
    assert!(described(vcx, t("perm.channel.mute.hint")));
    assert_eq!(
        choices(vcx, t("perm.move")),
        chosen(&[("Allow", false), ("Default", true), ("Deny", false)])
    );
    click_in_dialog(vcx, "RadioButton", &format!("Deny, {mute}"));
    redraw(vcx);
    assert_eq!(
        choices(vcx, mute),
        chosen(&[("Default", false), ("Deny", true)])
    );
}

/// g06: nothing is set for Create invites in a channel; the link opens Roles, at once when nothing is unsaved.
#[gpui::test]
fn create_invites_links_to_roles(cx: &mut TestAppContext) {
    let (view, body, vcx, _test) = lounge(cx, 0, 0);
    let invite = t("perm.invite");
    assert_eq!(choices(vcx, invite), chosen(&[]));
    assert!(described(vcx, t("perm.channel.invite.hint")));
    click_in_dialog(vcx, "Link", &named("perm.channel.openRoles.name", invite));
    redraw(vcx);
    assert!(!body.read_with(vcx, |b, _| b.dialog_open()));
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Roles)
    );
}

/// The server cannot read who a message mentions: the row says who checks this right.
#[gpui::test]
fn mention_everyone_says_that_the_apps_check_it(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "general", |s| {
        crew_in(s, "general", 0, 0)
    });
    assert!(described(
        vcx,
        "Checked by members’ apps, since the server cannot read messages."
    ));
}

/// g05, g07, g08: a stored choice that does nothing is said, stays through a Save of something else, and goes only with
/// "clear it", which changes the draft and hands the focus to the row's control.
#[gpui::test]
fn a_stored_choice_that_does_nothing_is_flagged_and_cleared(cx: &mut TestAppContext) {
    let (mute, invite) = (perm::MUTE_MEMBERS, perm::CREATE_INVITE);
    let (_view, _body, vcx, test) = lounge(cx, mute, invite);
    let tree = tree_now(vcx);
    assert!(says(&tree, t("perm.channel.stale.allow")), "Mute members");
    assert!(says(&tree, t("perm.channel.stale.deny")), "Create invites");
    let label = t("perm.mute");
    assert_eq!(
        choices(vcx, label),
        chosen(&[("Default", true), ("Deny", false)]),
        "an Allow that gives nothing reads as the default"
    );
    // Choosing what is shown is no change, so it clears nothing.
    click_in_dialog(vcx, "RadioButton", &format!("Default, {label}"));
    redraw(vcx);
    assert!(says(&tree_now(vcx), t("perm.channel.stale.allow")));

    click_in_dialog(vcx, "Button", &named("perm.channel.clear.allow", label));
    redraw(vcx);
    assert!(!says(&tree_now(vcx), t("perm.channel.stale.allow")));
    assert!(says(&tree_now(vcx), t("perm.channel.stale.deny")));
    assert_eq!(
        focused(vcx).map(|(_, name)| name),
        Some(format!("Default, {label}"))
    );
    assert!(test.calls.borrow().is_empty(), "the draft only");

    click_in_dialog(
        vcx,
        "Button",
        &named("perm.channel.clear.deny", t("perm.invite")),
    );
    redraw(vcx);
    assert_eq!(
        focused(vcx).map(|(_, name)| name),
        Some(named("perm.channel.openRoles.name", t("perm.invite")))
    );
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    assert_eq!(saved_masks(&test), [(0, 0)]);
}

/// A Save keeps the bits the grid does not offer.
#[gpui::test]
fn a_stored_choice_stays_until_it_is_cleared(cx: &mut TestAppContext) {
    let (mute, invite) = (perm::MUTE_MEMBERS, perm::CREATE_INVITE);
    let (_view, _body, vcx, test) = lounge(cx, mute | invite, 0);
    click_in_dialog(vcx, "RadioButton", &format!("Deny, {}", t("perm.speak")));
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    assert_eq!(saved_masks(&test), [(mute | invite, perm::SPEAK)]);
}

/// g09: a right the viewer lacks here: the reason in the hint's place, still a tab stop, and no key or click changes it.
#[gpui::test]
fn a_locked_row_says_why_and_takes_focus(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, 0);
        viewer_lacks(s, perm::MOVE_MEMBERS);
    });
    let label = t("perm.move");
    let why = named("perm.channel.locked", label);
    assert!(described(vcx, &why));
    assert!(!described(vcx, t("perm.channel.move.hint")));
    assert!(has(
        vcx,
        "RadioGroup",
        &named("perm.channel.locked.name", label)
    ));
    let shown = format!("Default, {label}");
    assert!(node(vcx, "RadioButton", &shown).unwrap().disabled);
    let before = choices(vcx, label);
    assert_eq!(
        before,
        chosen(&[("Allow", false), ("Default", true), ("Deny", false)])
    );
    let mut reached = false;
    for _ in 0..80 {
        press(vcx, "tab");
        if focused(vcx).is_some_and(|(_, name)| name == shown) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the locked row");
    press(vcx, "left");
    redraw(vcx);
    assert_eq!(focused(vcx).map(|(_, name)| name), Some(shown));
    click_in_dialog(vcx, "RadioButton", &format!("Allow, {label}"));
    redraw(vcx);
    assert_eq!(choices(vcx, label), before);
}

/// The instance takes an entry whole: while it names a right the viewer lacks, that right can only go back to Default, and
/// no other row changes. Once it has gone back, they do.
#[gpui::test]
fn an_entry_with_a_right_the_viewer_lacks_opens_when_it_is_put_back(cx: &mut TestAppContext) {
    let (_view, _body, vcx, test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, perm::MOVE_MEMBERS);
        viewer_lacks(s, perm::MOVE_MEMBERS);
    });
    let (moving, speak) = (t("perm.move"), t("perm.speak"));
    let closed = named("perm.channel.entryHolds", moving);
    assert!(described(vcx, &closed));
    assert!(described(vcx, &named("perm.channel.onlyDefault", moving)));
    let radio = |choice: &str, right: &str| format!("{choice}, {right}");
    let off = |vcx: &mut VisualTestContext, name: &str| {
        let radio = node(vcx, "RadioButton", name);
        radio.unwrap_or_else(|| panic!("{name}")).disabled
    };
    assert!(off(vcx, &radio("Deny", speak)));
    assert!(off(vcx, &radio("Allow", moving)));
    assert!(!off(vcx, &radio("Default", moving)));

    click_in_dialog(vcx, "RadioButton", &radio("Default", moving));
    redraw(vcx);
    assert!(!described(vcx, &closed));
    assert!(described(vcx, &named("perm.channel.locked", moving)));
    assert!(off(vcx, &radio("Default", moving)), "and there it stays");
    assert!(!off(vcx, &radio("Deny", speak)));
    click_in_dialog(vcx, "RadioButton", &radio("Deny", speak));
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    assert_eq!(saved_masks(&test), [(0, perm::SPEAK)]);
}

/// Two of them: neither goes back alone, so each names the other.
#[gpui::test]
fn two_rights_the_viewer_lacks_go_back_together(cx: &mut TestAppContext) {
    let two = perm::MOVE_MEMBERS | perm::MUTE_MEMBERS;
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, two);
        viewer_lacks(s, two);
    });
    let (moving, mute) = (t("perm.move"), t("perm.mute"));
    let together = |name, other| {
        let names = [("name", name), ("other", other)];
        dilla_desktop::strings::tf("perm.channel.defaultTogether", &names)
    };
    assert!(described(vcx, &together(moving, mute)) && described(vcx, &together(mute, moving)));
    click_in_dialog(vcx, "RadioButton", &format!("Default, {moving}"));
    redraw(vcx);
    assert!(described(vcx, &named("perm.channel.onlyDefault", mute)));
}

/// A stored Allow for Mute members has no choice of its own to leave, so "clear it" is the way back to Default for a viewer
/// who lacks the right. Where another right closes the entry, the instance would refuse that too, and it is not offered.
#[gpui::test]
fn clear_it_stands_where_the_instance_takes_it(cx: &mut TestAppContext) {
    let (_view, _body, vcx, test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", perm::MUTE_MEMBERS, 0);
        viewer_lacks(s, perm::MUTE_MEMBERS);
    });
    let clear = named("perm.channel.clear.allow", t("perm.mute"));
    assert!(described(
        vcx,
        &named("perm.channel.onlyDefault", t("perm.mute"))
    ));
    click_in_dialog(vcx, "Button", &clear);
    redraw(vcx);
    assert!(!has(vcx, "Button", &clear));
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    assert_eq!(saved_masks(&test), [(0, 0)]);
}

#[gpui::test]
fn clear_it_is_not_offered_where_the_entry_is_closed(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", perm::MUTE_MEMBERS, perm::MOVE_MEMBERS);
        viewer_lacks(s, perm::MOVE_MEMBERS);
    });
    assert!(says(&tree_now(vcx), t("perm.channel.stale.allow")));
    let clear = named("perm.channel.clear.allow", t("perm.mute"));
    assert!(!has(vcx, "Button", &clear));
}

/// The same by keyboard: the arrow goes to Default and to no other choice.
#[gpui::test]
fn a_right_the_viewer_lacks_goes_back_by_keyboard(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, perm::MOVE_MEMBERS);
        viewer_lacks(s, perm::MOVE_MEMBERS);
    });
    let moving = t("perm.move");
    let deny = format!("Deny, {moving}");
    for _ in 0..80 {
        if focused(vcx).is_some_and(|(_, name)| name == deny) {
            break;
        }
        press(vcx, "tab");
    }
    assert_eq!(focused(vcx).map(|(_, name)| name), Some(deny.clone()));
    press(vcx, "right");
    redraw(vcx);
    assert_eq!(
        focused(vcx).map(|(_, name)| name),
        Some(deny),
        "not to Allow"
    );
    press(vcx, "left");
    redraw(vcx);
    let default = format!("Default, {moving}");
    assert_eq!(focused(vcx).map(|(_, name)| name), Some(default));
    assert!(choices(vcx, moving)[1].1);
}

/// An Allow for Mute members under a Deny for @everyone works, so it is neither flagged nor hidden. As soon as that Deny
/// goes, in the same draft, it does nothing.
#[gpui::test]
fn an_allow_that_lifts_a_deny_is_told_as_one(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", perm::MUTE_MEMBERS, 0);
        let (community, lounge) = (s.communities[0].id, channel(s, "Lounge"));
        let everyone = s.roles.access_of(community).everyone_id.expect("read");
        let rows = s.roles.overwrites.get_mut(&community).unwrap();
        rows.get_mut(&lounge).unwrap().push(OverwriteSummary {
            kind: 0,
            target_id: everyone,
            allow: 0,
            deny: perm::MUTE_MEMBERS,
        });
    });
    let mute = t("perm.mute");
    assert_eq!(
        choices(vcx, mute),
        chosen(&[("Allow", true), ("Default", false), ("Deny", false)])
    );
    assert!(described(vcx, t("perm.channel.mute.lifts.hint")));
    let clear = named("perm.channel.clear.allow", mute);
    assert!(!has(vcx, "Button", &clear));
    assert!(!says(&tree_now(vcx), t("perm.channel.stale.allow")));

    click_in_dialog(vcx, "Button", t("chperm.everyone"));
    redraw(vcx);
    click_in_dialog(vcx, "RadioButton", &format!("Default, {mute}"));
    redraw(vcx);
    click_in_dialog(vcx, "Button", "crew");
    redraw(vcx);
    assert!(has(vcx, "Button", &clear));
}

/// Nobody but the Bot posts in the releases channel, whoever looks.
#[gpui::test]
fn sending_is_fixed_in_the_releases_channel(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "general", |s| {
        crew_in(s, "general", 0, 0);
        let general = channel(s, "general");
        s.threads.releases_channels.insert(general);
    });
    assert!(described(vcx, t("perm.channel.releases")));
    let radio = |right: &str| format!("Deny, {right}");
    let send = node(vcx, "RadioButton", &radio(t("perm.send"))).unwrap();
    assert!(send.disabled);
    let attach = node(vcx, "RadioButton", &radio(t("perm.attach"))).unwrap();
    assert!(!attach.disabled);
}

/// What an entry is for can say more than its rows: administrators, and the Bot.
#[gpui::test]
fn an_entry_for_administrators_says_they_keep_every_right(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, perm::SPEAK);
        let community = s.communities[0].id;
        let roles = s.server_admin.roles.get_mut(&community).unwrap();
        roles.iter_mut().find(|r| r.id == CREW).unwrap().allow = perm::ADMINISTRATOR;
    });
    assert!(says(&tree_now(vcx), t("perm.channel.administrators")));
}

/// The longest line of a fold wraps inside the dialog.
#[gpui::test]
fn a_folds_line_stays_in_the_dialog(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = grid(cx, "channel-permissions-b", "general", |s| {
        crew_in(s, "general", perm::CONTROL_MUSIC, 0);
    });
    let tree = tree_now(vcx);
    let right = |wanted: &dyn Fn(&Node) -> bool| {
        let node = tree.nodes.iter().rfind(|n| wanted(n)).expect("drawn");
        let [x, _, width, _] = node.bounds.expect("bounds");
        x + width
    };
    let note = right(&|n| {
        n.role == "Paragraph"
            && n.name()
                .is_some_and(|l| l.contains(t("perm.channel.musicInCall")))
    });
    let edge = right(&|n| n.role == "Button" && n.name() == Some(t("admin.channel.save")));
    assert!(note <= edge, "{note} beyond {edge}");
}

/// A choice stored in a folded group is counted there.
#[gpui::test]
fn a_fold_counts_what_is_set_in_it(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = lounge(cx, 0, perm::SEND_MESSAGES | perm::PIN_MESSAGES);
    let set = tf("perm.channel.folded.set", &[("n", "2")]);
    let count = tf("perm.channel.folded.n", &[("n", "9")]);
    let name = format!("{}, {count}, {set}", t("perm.group.text"));
    assert!(has(vcx, "Button", &name));
}

/// g02, g10: the rights that mean nothing in this kind of channel are folded, with the fact, and open on a press.
#[gpui::test]
fn the_other_kinds_rights_are_folded(cx: &mut TestAppContext) {
    let count = |n: &str| tf("perm.channel.folded.n", &[("n", n)]);
    let folded = |group: &str, count: &str| format!("{}, {count}", t(group));
    let (_view, _body, vcx, _test) = lounge(cx, 0, 0);
    let text = folded("perm.group.text", &count("9"));
    assert_eq!(node(vcx, "Button", &text).unwrap().expanded, Some(false));
    assert!(says(&tree_now(vcx), t("perm.channel.noMessages")));
    assert!(choices(vcx, t("perm.send")).is_empty());
    assert!(
        !choices(vcx, t("perm.music")).is_empty(),
        "music plays here"
    );
    click_in_dialog(vcx, "Button", &text);
    redraw(vcx);
    assert_eq!(choices(vcx, t("perm.send")).len(), 3);
    assert_eq!(
        node(vcx, "Button", t("perm.group.text")).unwrap().expanded,
        Some(true)
    );
}

#[gpui::test]
fn a_text_channel_folds_voice_and_music(cx: &mut TestAppContext) {
    let count = tf("perm.channel.folded.n", &[("n", "7")]);
    let (_view, body, vcx, _test) = grid(cx, "bot-channel", "general", |s| {
        crew_in(s, "general", 0, 0)
    });
    let voice = format!("{}, {count}", t("perm.group.voice"));
    let music = format!(
        "{}, {}",
        t("perm.group.music"),
        t("perm.channel.folded.one")
    );
    assert!(has(vcx, "Button", &voice));
    assert!(has(vcx, "Button", &music));
    assert!(says(&tree_now(vcx), t("perm.channel.noCall")));
    assert_eq!(choices(vcx, t("perm.send")).len(), 3);
    // A Bot channel takes the commands, but the right is read in the call's channel.
    let general = channel(&fixture("bot-channel"), "general");
    vcx.update(|_, cx| body.update(cx, |b, cx| b.set_bot_channel(general, true, cx)));
    redraw(vcx);
    assert!(has(vcx, "Button", &music));
    assert!(says(&tree_now(vcx), t("perm.channel.musicInCall")));
    assert!(has(vcx, "Button", &voice));
}

/// g13: with something unsaved the link asks first, over the dialog; Keep editing hands the focus back to it.
#[gpui::test]
fn going_to_roles_asks_about_unsaved_changes(cx: &mut TestAppContext) {
    let (view, body, vcx, test) = lounge(cx, 0, 0);
    let link = named("perm.channel.openRoles.name", t("perm.invite"));
    click_in_dialog(vcx, "RadioButton", &format!("Deny, {}", t("perm.speak")));
    redraw(vcx);
    click_in_dialog(vcx, "Link", &link);
    redraw(vcx);
    assert!(described(
        vcx,
        &named("chperm.toRoles.permissions", "Lounge")
    ));
    assert_eq!(
        focused(vcx).map(|(_, name)| name).as_deref(),
        Some(t("settings.editing.keepEditing"))
    );
    press(vcx, "escape");
    redraw(vcx);
    assert!(body.read_with(vcx, |b, _| b.dialog_open()), "still editing");
    assert_eq!(focused(vcx).map(|(_, name)| name), Some(link.clone()));
    assert_eq!(
        choices(vcx, t("perm.speak"))[2],
        ("Deny".to_owned(), true),
        "the draft is kept"
    );

    click_in_dialog(vcx, "Link", &link);
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("settings.editing.discard"));
    redraw(vcx);
    assert!(!body.read_with(vcx, |b, _| b.dialog_open()));
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Roles)
    );
    assert!(test.calls.borrow().is_empty(), "nothing was sent");
}

/// n2: every choice of the grid is named with its right.
#[gpui::test]
fn radio_names_carry_the_right(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = lounge(cx, 0, 0);
    let rights: Vec<&str> = PERM_GROUPS
        .iter()
        .flat_map(|(_, keys)| keys.iter())
        .filter(|(_, bit)| channel_grid_bits(*bit))
        .map(|(key, _)| t(&format!("perm.{key}")))
        .collect();
    let radios: Vec<String> = tree_now(vcx)
        .nodes
        .iter()
        .filter(|n| n.role == "RadioButton")
        .map(|n| n.name().unwrap_or_default().to_owned())
        .collect();
    assert!(!radios.is_empty());
    for name in radios {
        let (choice, right) = name.split_once(", ").unwrap_or((&name, ""));
        assert!(["Allow", "Default", "Deny"].contains(&choice), "{name}");
        assert!(rights.contains(&right), "{name}");
    }
}

/// A hint wraps in its row, over two lines at most but Mute members' (n4), at both widths and with every group open.
#[gpui::test]
fn hints_wrap_to_two_lines_at_most_but_mute(cx: &mut TestAppContext) {
    let (_view, _body, vcx, _test) = lounge(cx, 0, 0);
    let count = tf("perm.channel.folded.n", &[("n", "9")]);
    click_in_dialog(vcx, "Button", &format!("{}, {count}", t("perm.group.text")));
    for width in [1440.0, 900.0] {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(3000.0)));
        redraw(vcx);
        let mut wrapped = 0;
        for (key, bit) in PERM_GROUPS.iter().flat_map(|(_, keys)| keys.iter()) {
            if !channel_grid_bits(*bit) {
                continue;
            }
            let bounds = vcx
                .debug_bounds(Box::leak(format!("perm-hint-{bit}").into_boxed_str()))
                .unwrap_or_else(|| panic!("{key} has a hint"));
            let lines = (f32::from(bounds.size.height) / 16.0).round() as usize;
            wrapped += usize::from(lines > 1);
            let most = if *bit == perm::MUTE_MEMBERS { 4 } else { 2 };
            assert!(
                (1..=most).contains(&lines),
                "{key}: {lines} lines at {width}"
            );
            assert!(
                f32::from(bounds.size.width) <= 488.0,
                "{key} stays in the dialog at {width}: {bounds:?}"
            );
        }
        assert!(wrapped >= 4, "the long hints wrap and are not cut");
    }
}
