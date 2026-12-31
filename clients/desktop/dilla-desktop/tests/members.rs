//! Task 14's parity, behaviour and keyboard tests for the members area (standard procedure S4-S6).
//!
//! - The fixture tests (no server, automation build) hold the members and roles facets of the parity fixtures to the
//!   rank rule: what the views would offer the viewer is what `features::roles::rank` allows.
//! - `parity_members_*` and `parity_server_settings_*` compare each fixture with its web reference
//!   (`parity::screen::assert_screen`). They are `#[ignore]`d until their prerequisites land: the references are
//!   stored shots of the retired web client, and the settings host draws the `/c/<id>/settings/<section>` route (Tasks 1b and 15); the two shot
//!   references wait for the T6c parity pass (R22). Each test names its blocker.
//! - The behaviour tests port e2e specs; they need the same app hosting and a real dillad.

#![cfg(feature = "automation")]

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use dilla_client::state::{CommunityId, UserId};
use dilla_desktop::fixture::Fixture;
use dilla_desktop::screens::members::may_moderate;
use dilla_parity::Driver;
use dilla_parity::screen::assert_screen;

/// What the window drew under `id`: a debug selector, or an automation probe (the redesigned Roles page names its rows
/// and options with probes).
fn seen(
    w: gpui::WindowId,
    vcx: &mut gpui::VisualTestContext,
    id: &'static str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    vcx.debug_bounds(id)
        .or_else(|| dilla_desktop::automation::probed(w, id))
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures")
        .join(format!("{name}.json"))
}

fn load(name: &str) -> Fixture {
    Fixture::load(&fixture_path(name), None).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn user(f: &Fixture, c: CommunityId, username: &str) -> UserId {
    f.state.members[&c]
        .iter()
        .find(|m| m.username == username)
        .unwrap_or_else(|| panic!("{username} is a member"))
        .user_id
}

#[test]
fn the_owner_fixture_may_moderate_everyone_but_herself() {
    let f = load("members/pane");
    let c = f.state.communities[0].id;
    let access = f.state.roles.access_of(c);
    assert!(access.loaded && access.owner && access.kick_members && access.ban_members);
    assert!(may_moderate(&f.state, c, user(&f, c, "mira")));
    assert!(may_moderate(&f.state, c, user(&f, c, "bjorn")));
    assert!(!may_moderate(&f.state, c, user(&f, c, "ada")));
    // The facets land: presence for every member, the role with its holder.
    assert_eq!(f.state.people.presence[&c].len(), 3);
    let crew = f
        .state
        .roles
        .roles_of(c)
        .iter()
        .find(|r| r.name == "crew")
        .unwrap();
    assert_eq!((crew.position, crew.color, crew.members), (1, 0x5A_A8E6, 1));
    assert!(
        f.state.members[&c]
            .iter()
            .any(|m| m.username == "mira" && m.role_ids == [crew.id])
    );
}

#[test]
fn a_moderator_fixture_ranks_below_the_owner_and_above_only_lower_roles() {
    let f = load("members/pane-b");
    let c = f.state.communities[0].id;
    let access = f.state.roles.access_of(c);
    // ada holds role 14 of 15 (kick, ban, moderate, manage roles), mira owns the server.
    assert!(access.loaded && !access.owner);
    assert!(
        access.kick_members && access.ban_members && access.moderate_members && access.manage_roles
    );
    assert_eq!(access.top, 14);
    assert!(
        !may_moderate(&f.state, c, user(&f, c, "mira")),
        "never the owner"
    );
    assert!(
        !may_moderate(&f.state, c, user(&f, c, "ada")),
        "never oneself"
    );
    assert!(
        may_moderate(&f.state, c, user(&f, c, "gunnar")),
        "a lower role"
    );
    assert!(
        !may_moderate(&f.state, c, user(&f, c, "tove")),
        "a role above her own (15)"
    );
    assert_eq!(
        f.state.roles.roles_of(c).len(),
        16,
        "15 roles and @everyone"
    );
    assert_eq!(f.state.members[&c].len(), 12);
}

/// Fix round 1 (1): the role editor disables a bit the manager does not hold (RolesSection.tsx `mine`), and every bit of
/// a role at or above her rank.
#[test]
fn a_manager_cannot_toggle_a_bit_they_lack() {
    use dilla_client::features::roles::PermLock;
    use dilla_client::features::roles::perm::{self, PermKey};
    use dilla_desktop::screens::members::{my_bits, permission_locks};
    let f = load("members/pane-b");
    let c = f.state.communities[0].id;
    let mine = my_bits(&f.state, c);
    assert_ne!(mine, perm::PERM_ALL);
    assert!(mine & perm::BAN_MEMBERS != 0 && mine & perm::ADMINISTRATOR == 0);
    let roles = f.state.roles.roles_of(c).to_vec();
    let low = roles.iter().find(|r| r.name == "role number 01").unwrap();
    let locks = permission_locks(&f.state, c, low);
    let lock = |k: PermKey| locks.iter().find(|(key, _)| *key == k).unwrap().1;
    assert_eq!(lock(PermKey::Ban), None, "a held bit may be toggled");
    assert_eq!(lock(PermKey::Admin), Some(PermLock::NotHeld));
    assert_eq!(lock(PermKey::ManageServer), Some(PermLock::NotHeld));
    let high = roles
        .iter()
        .find(|r| r.name == "harbour masters of the northern fleet")
        .unwrap();
    assert!(
        permission_locks(&f.state, c, high)
            .iter()
            .all(|(_, l)| *l == Some(PermLock::Locked))
    );
    // The owner holds everything.
    let f = load("members/pane");
    let c = f.state.communities[0].id;
    assert_eq!(my_bits(&f.state, c), perm::PERM_ALL);
}

/// Fix round 1 (4): MemberRolesFlow's list: highest first without @everyone, rank and bit locks, and nothing once the
/// target has left.
#[test]
fn the_assign_dialog_locks_by_rank_and_bits_and_ends_when_the_target_leaves() {
    use dilla_client::features::roles::AssignLock;
    use dilla_desktop::screens::members::assign_items;
    let mut f = load("members/pane-b");
    let c = f.state.communities[0].id;
    let gunnar = user(&f, c, "gunnar");
    let items = assign_items(&f.state, c, gunnar).expect("gunnar is a member");
    assert_eq!(items.len(), 15);
    assert!(items.windows(2).all(|w| w[0].0.position >= w[1].0.position));
    let by = |name: &str| {
        items
            .iter()
            .find(|(r, _, _)| r.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(
        by("harbour masters of the northern fleet").2,
        Some(AssignLock::Rank)
    );
    assert_eq!(
        by("role number 14").2,
        Some(AssignLock::Rank),
        "her own top role"
    );
    assert_eq!(by("role number 01").2, None);
    assert!(by("role number 11").1, "gunnar holds role 11");
    f.state
        .members
        .get_mut(&c)
        .unwrap()
        .retain(|m| m.user_id != gunnar);
    assert!(assign_items(&f.state, c, gunnar).is_none());
}

/// Fix round 1 (3): deleting a role asks first (RolesSection.tsx DeleteRole): the request opens the confirmation and
/// sends nothing; cancelling closes it.
#[gpui::test]
fn deleting_a_role_goes_through_its_confirmation(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::members::{
        cancel_role_delete, pending_role_delete, request_role_delete,
    };
    let c = CommunityId([7; 16]);
    let w = cx
        .add_empty_window()
        .update(|window, _| window.window_handle().window_id());
    let other = cx
        .add_empty_window()
        .update(|window, _| window.window_handle().window_id());
    cx.update(|cx| {
        assert_eq!(pending_role_delete(w, cx), None);
        request_role_delete(w, c, [9; 16], "crew".into(), cx);
        assert_eq!(pending_role_delete(w, cx), Some((c, [9; 16])));
        // Final review sweep: the confirmation is its window's; another window has none, and its cancel leaves it.
        assert_eq!(pending_role_delete(other, cx), None);
        cancel_role_delete(other, cx);
        assert_eq!(pending_role_delete(w, cx), Some((c, [9; 16])));
        cancel_role_delete(w, cx);
        assert_eq!(pending_role_delete(w, cx), None);
    });
}

#[test]
fn every_members_fixture_parses_and_the_pane_ones_open_the_channel() {
    for name in [
        "members/pane",
        "members/profile-card",
        "members/context-menu",
        "members/moderation-dialog",
    ] {
        for b in ["", "-b"] {
            let f = load(&format!("{name}{b}"));
            assert!(f.line().starts_with(&format!("fixture {name}{b} ")));
        }
    }
    for name in ["members", "roles", "self-roles", "bans", "moderation-log"] {
        for b in ["", "-b"] {
            let path = fixture_path(&format!("server-settings/{name}{b}"));
            let text = std::fs::read_to_string(&path).unwrap();
            dilla_client::testing::spec::ScreenFixture::parse(&text)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
    }
}

// ---- the Roles section (RolesSection.tsx): its view of the fixtures, and the shipping window ----

fn hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// The settings redesign's order and the open role: the roles from the highest down, then @everyone; with nothing chosen
/// the top role opens.
#[test]
fn the_roles_section_lists_highest_first_everyone_last_and_opens_the_top_role() {
    use dilla_desktop::screens::members::roles::RolesView;
    let f = load("server-settings/roles-b");
    let c = f.state.communities[0].id;
    let view = RolesView::of(&f.state, c, None, None);
    let names: Vec<&str> = view.ordered.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names[0], "harbour masters of the northern fleet");
    assert_eq!(names[1], "role number 14");
    assert_eq!(names[14], "role number 01");
    assert_eq!(names[15], "@everyone");
    assert_eq!(
        view.role.as_ref().map(|r| r.name.as_str()),
        Some("harbour masters of the northern fleet")
    );
    // A chosen role opens while it is listed; one that is gone falls back to the top role.
    let low = view.ordered[14].id;
    let chosen = RolesView::of(&f.state, c, Some(low), None);
    assert_eq!(chosen.role.as_ref().map(|r| r.id), Some(low));
    let gone = RolesView::of(&f.state, c, Some([0xEE; 16]), None);
    assert_eq!(gone.role.as_ref().map(|r| r.name.as_str()), Some(names[0]));
    let f = load("server-settings/roles");
    let c = f.state.communities[0].id;
    let view = RolesView::of(&f.state, c, None, None);
    assert_eq!(view.role.as_ref().map(|r| r.name.as_str()), Some("crew"));
}

/// The rank rule (RolesSection.tsx `locked`, `editable`) and the grid by the one resolver (`mine`): ada ranks at role 14
/// of 15 (manage roles, kick, ban, moderate) under mira, the owner. Role 15 and her own role 14 are at or above her rank:
/// read-only, every switch locked, no menu, no name or colour change. Role 01 is below her: the bits she holds may change,
/// the ones she lacks are locked as not held; the patches carry exactly the change.
#[test]
fn the_roles_section_locks_at_or_above_my_rank_and_the_bits_i_lack() {
    use dilla_client::features::roles::PermLock;
    use dilla_client::features::roles::perm::{self, PermKey};
    use dilla_desktop::screens::members::roles::{NameProblem, RoleMenu, RolesView};
    let f = load("server-settings/roles-b");
    let c = f.state.communities[0].id;
    let by = |name: &str| {
        RolesView::of(&f.state, c, None, None)
            .ordered
            .into_iter()
            .find(|r| r.name == name)
            .unwrap()
    };
    for name in ["harbour masters of the northern fleet", "role number 14"] {
        let view = RolesView::of(&f.state, c, Some(by(name).id), None);
        assert!(
            view.can_manage && !view.editable,
            "{name} is at or above her rank"
        );
        let role = view.role.clone().unwrap();
        assert!(
            view.permission_rows(role.allow)
                .iter()
                .flat_map(|(_, rows)| rows)
                .all(|(_, _, lock)| *lock == Some(PermLock::Locked))
        );
        assert_eq!(
            view.permission_patch(role.allow, PermKey::View, false),
            None
        );
        assert_eq!(view.name_patch("renamed"), Ok(None));
        assert_eq!(view.color_patch(role.color, 0x5A_A8E6), None);
        assert!(view.menu(role.id).is_empty());
    }
    let low = by("role number 01");
    let view = RolesView::of(&f.state, c, Some(low.id), None);
    assert!(view.editable);
    let rows = view.permission_rows(low.allow);
    let lock = |k: PermKey| {
        rows.iter()
            .flat_map(|(_, r)| r)
            .find(|(key, _, _)| *key == k)
            .unwrap()
            .2
    };
    assert_eq!(lock(PermKey::Kick), None, "a bit she holds");
    assert_eq!(lock(PermKey::ManageChannels), Some(PermLock::NotHeld));
    assert_eq!(lock(PermKey::Admin), Some(PermLock::NotHeld));
    let patch = view
        .permission_patch(low.allow, PermKey::Kick, true)
        .unwrap();
    assert_eq!(patch.allow, Some(low.allow | perm::KICK_MEMBERS));
    assert_eq!(
        view.permission_patch(low.allow, PermKey::ManageChannels, true),
        None
    );
    assert_eq!(
        view.name_patch("  deck hands  ")
            .unwrap()
            .unwrap()
            .name
            .as_deref(),
        Some("deck hands")
    );
    assert_eq!(view.name_patch("role number 01"), Ok(None));
    assert_eq!(view.name_patch("   "), Err(NameProblem::Empty));
    assert_eq!(view.name_patch(&"é".repeat(51)), Err(NameProblem::Long));
    assert_eq!(
        view.color_patch(low.color, 0x7C_FF8E).unwrap().color,
        Some(0x7C_FF8E)
    );
    // Role 01 is the lowest she may move: up, not down.
    assert_eq!(
        view.menu(low.id),
        [
            RoleMenu::Up,
            RoleMenu::Hoist(false),
            RoleMenu::Mentionable(false),
            RoleMenu::Delete
        ]
    );
    // @everyone has a name and no colour of its own.
    let everyone = view.ordered.last().cloned().expect("@everyone");
    let view = RolesView::of(&f.state, c, Some(everyone.id), None);
    assert!(view.editable);
    assert_eq!(view.name_patch("all"), Ok(None));
    assert_eq!(view.color_patch(0, 0x7C_FF8E), None);
    assert!(view.menu(everyone.id).is_empty());
}

/// RolesSection.tsx in the shipping window (the roles-b fixture): the top role opens first, every switch locked; a click
/// on role 01 opens it, where a bit ada holds may change and one she lacks stays locked; Up walks the list.
#[test]
fn the_roles_section_selects_a_role_and_locks_by_rank_in_the_window() {
    let f = load("server-settings/roles-b");
    let c = f.state.communities[0].id;
    let roles = f.state.roles.roles_of(c).to_vec();
    let id_of = |name: &str| hex(&roles.iter().find(|r| r.name == name).unwrap().id);
    let (top, low) = (
        id_of("harbour masters of the northern fleet"),
        id_of("role number 01"),
    );
    let mut app = Driver::launch_fixture(&fixture_path("server-settings/roles-b"), None, &[]);
    app.wait_for(&format!("role-open-{top}"), Duration::from_secs(60));
    app.wait_idle();
    // Kick and Manage channels are in Moderation, closed until it is opened (README §8b): Expand all opens it.
    app.click("roles-expand-all");
    app.wait_idle();
    assert!(app.element("perm-view-locked").is_some());
    assert!(app.element("perm-kick-locked").is_some());
    app.click(&format!("role-{low}"));
    app.wait_idle();
    assert!(app.element(&format!("role-open-{low}")).is_some());
    assert!(app.element(&format!("role-open-{top}")).is_none());
    assert!(app.element("perm-kick-locked").is_none(), "she holds kick");
    assert!(app.element("perm-view-on").is_some());
    assert!(app.element("perm-manageChannels-locked").is_some());
    // Up from role 01 reaches role 02.
    app.press("up");
    app.wait_idle();
    assert_eq!(
        app.focused().as_deref(),
        Some(format!("role-{}", id_of("role number 02")).as_str())
    );
}

/// e2e/web/roles.spec.ts (the role editor half), against a real dillad: a manager whose role ranks second of three. The
/// section's view of her client opens the top role read-only and sends nothing for it; the instance refuses the same
/// change made around the view (403), so the gate is advisory and the rank rule is the instance's. Below her rank, the
/// view's patches (a permission she holds, a name, a colour) save through the client roles API and reach the owner; a
/// bit she lacks is locked in the view and refused by the instance.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_roles_section_edits_below_my_rank_and_is_refused_above_it() {
    use dilla_client::features::roles::PermLock;
    use dilla_client::features::roles::perm::{self, PermKey};
    use dilla_client::state::AppState;
    use dilla_desktop::screens::members::roles::RolesView;
    use support::world;

    let host = tokio::task::spawn_blocking(|| world::start_host("w2e-roles", "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let owner = world::sign_up(&host, &invite, "olof", "Olof", "w2e-roles").await;
    let ada = world::sign_up(&host, &invite, "ada", "Ada", "w2e-roles").await;
    let (host, owner, ada, c) = tokio::task::spawn_blocking(move || {
        let c = world::community(&host, &owner, "crew", &[&ada]);
        world::clear_session(&owner);
        world::clear_session(&ada);
        (host, owner, ada, CommunityId(c))
    })
    .await
    .unwrap();
    let (olof, ada_client) = (world::start(&owner).await, world::start(&ada).await);
    let within = Duration::from_secs(30);
    world::wait_for(&olof, within, "the member list", |s| {
        s.members.get(&c).is_some_and(|m| m.len() == 2)
    })
    .await;
    olof.roles().load_access(c).await.unwrap();
    // The owner makes three roles (each where the client's `create_position` puts it), then reads their ranks: the lowest
    // is "low", the middle one becomes ada's (manage roles and kick), the highest is "high".
    // Each waits for the one before it in the owner's view: the client places a role by the roles it holds.
    for (n, name) in ["one", "two", "three"].into_iter().enumerate() {
        olof.roles()
            .create_role(c, name, 0x5A_A8E6, false, false, perm::VIEW_CHANNEL)
            .await
            .unwrap();
        world::wait_for(&olof, within, "the new role", |s| {
            s.roles.roles_of(c).len() == n + 2
        })
        .await;
    }
    let ranked = world::wait_for(&olof, within, "the three roles", |s| {
        s.roles.roles_of(c).len() == 4
    })
    .await;
    let mut made: Vec<_> = ranked
        .roles
        .roles_of(c)
        .iter()
        .filter(|r| r.position > 0)
        .map(|r| (r.position, r.id))
        .collect();
    made.sort();
    let (low, mods, high) = (made[0].1, made[1].1, made[2].1);
    olof.roles()
        .update_role(
            c,
            mods,
            dilla_client::features::roles::RolePatch {
                allow: Some(perm::VIEW_CHANNEL | perm::MANAGE_ROLES | perm::KICK_MEMBERS),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    olof.roles()
        .grant_role(c, UserId(ada.user_id), mods)
        .await
        .unwrap();

    // Ada's client reads her access: rank 2, manage roles.
    world::wait_for(&ada_client, within, "ada's member list", |s| {
        s.members.get(&c).is_some_and(|m| m.len() == 2)
    })
    .await;
    let loaded = |s: &AppState| {
        let a = s.roles.access_of(c);
        a.loaded
            && a.manage_roles
            && a.kick_members
            && s.roles.roles_of(c).len() == 4
            && s.members[&c]
                .iter()
                .any(|m| m.user_id.0 == ada.user_id && m.role_ids.contains(&mods))
    };
    let mut s = None;
    for _ in 0..20 {
        // The section's own read (`ensure_loaded`): the member list, then the access with the roles.
        ada_client.members().open(c).await.unwrap();
        ada_client.roles().load_access(c).await.unwrap();
        let now = ada_client.state().borrow().clone();
        if loaded(&now) {
            s = Some(now);
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let s = s.unwrap_or_else(|| {
        let now = ada_client.state().borrow().clone();
        panic!(
            "ada's access with her role: {:?}, {} roles",
            now.roles.access_of(c),
            now.roles.roles_of(c).len()
        )
    });

    // The top role opens first, read-only: the view sends nothing, and the instance refuses it anyway.
    let view = RolesView::of(&s, c, None, None);
    let open = view.role.clone().unwrap();
    assert_eq!(open.id, high);
    assert!(!view.editable);
    assert_eq!(view.permission_patch(open.allow, PermKey::Kick, true), None);
    let refused = ada_client
        .roles()
        .update_role(
            c,
            high,
            dilla_client::features::roles::RolePatch {
                allow: Some(perm::VIEW_CHANNEL | perm::KICK_MEMBERS),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.status, 403, "{refused}");
    // Her own role is at her rank: read-only too.
    assert!(!RolesView::of(&s, c, Some(mods), None).editable);

    // Below her rank: a bit she holds saves, a bit she lacks is locked and refused.
    let view = RolesView::of(&s, c, Some(low), None);
    assert!(
        view.editable,
        "{:?} top {} roles {:?}",
        view.role,
        view.top,
        s.roles.roles_of(c)
    );
    let role = view.role.clone().unwrap();
    let kick = view
        .permission_patch(role.allow, PermKey::Kick, true)
        .expect("she holds kick");
    ada_client.roles().update_role(c, low, kick).await.unwrap();
    let lock = view
        .permission_rows(role.allow)
        .into_iter()
        .flat_map(|(_, rows)| rows)
        .find(|(k, _, _)| *k == PermKey::ManageChannels)
        .unwrap()
        .2;
    assert_eq!(lock, Some(PermLock::NotHeld));
    assert_eq!(
        view.permission_patch(role.allow, PermKey::ManageChannels, true),
        None
    );
    let lacked = ada_client
        .roles()
        .update_role(
            c,
            low,
            dilla_client::features::roles::RolePatch {
                allow: Some(role.allow | perm::MANAGE_CHANNELS),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(lacked.status, 403, "{lacked}");
    let name = view.name_patch(" deck hands ").unwrap().unwrap();
    ada_client.roles().update_role(c, low, name).await.unwrap();
    let colour = view.color_patch(role.color, 0x7C_FF8E).unwrap();
    ada_client
        .roles()
        .update_role(c, low, colour)
        .await
        .unwrap();

    // The owner sees each change the section saved.
    let mut seen = false;
    for _ in 0..40 {
        olof.roles().load_access(c).await.unwrap();
        let s = olof.state().borrow().clone();
        if s.roles.roles_of(c).iter().any(|r| {
            r.id == low
                && r.name == "deck hands"
                && r.color == 0x7C_FF8E
                && r.allow == perm::VIEW_CHANNEL | perm::KICK_MEMBERS
        }) {
            seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(
        seen,
        "the owner sees low renamed, recoloured and given kick"
    );
    olof.stop();
    ada_client.stop();
    drop(host);
}

/// Wave 2 review I-E1 and I-E2, through the shipping window against a real dillad (e2e/web/roles.spec.ts toggles
/// through the UI): a manager whose role holds manage roles and kick opens Server settings > Roles. Two clicks on New
/// role in a row make one role (the second waits for the first), and it opens. A click on its Kick switch turns it on,
/// the status line says it saved, and the owner sees the bit. A click on Manage channels, a bit she lacks, stays locked
/// and sends nothing.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn the_roles_section_saves_through_the_window_and_makes_one_role_per_click(
    cx: &mut gpui::TestAppContext,
) {
    use dilla_client::features::roles::perm;
    use dilla_desktop::router::{Route, ServerSection};
    use dilla_desktop::screens::members::roles::status;
    use dilla_desktop::strings::{t, tf};
    use std::rc::Rc;
    use support::world;

    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let within = Duration::from_secs(30);
    let host = world::start_host("w2f3-roles-ui", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let (olof, ada) = rt.block_on(async {
        let olof = world::sign_up(&host, &invite, "olof", "Olof", "w2f3-roles-ui").await;
        let ada = world::sign_up(&host, &invite, "ada", "Ada", "w2f3-roles-ui").await;
        (olof, ada)
    });
    let c = CommunityId(world::community(&host, &olof, "crew", &[&ada]));
    world::clear_session(&olof);
    world::clear_session(&ada);
    let owner = rt.block_on(world::start(&olof));
    let client = rt.block_on(world::start(&ada));
    rt.block_on(async {
        world::wait_for(&owner, within, "the member list", |s| {
            s.members.get(&c).is_some_and(|m| m.len() == 2)
        })
        .await;
        owner.roles().load_access(c).await.unwrap();
        // Her role ranks fourth, with the three positions below it free: room for the roles she makes.
        let mut fillers = Vec::new();
        for name in ["f1", "f2", "f3"] {
            fillers.push(
                owner
                    .roles()
                    .create_role(c, name, 0, false, false, 0)
                    .await
                    .unwrap(),
            );
        }
        let mods = owner
            .roles()
            .create_role(
                c,
                "mods",
                0x5A_A8E6,
                false,
                false,
                perm::VIEW_CHANNEL | perm::MANAGE_ROLES | perm::KICK_MEMBERS,
            )
            .await
            .unwrap();
        owner
            .roles()
            .grant_role(c, UserId(ada.user_id), mods)
            .await
            .unwrap();
        for f in fillers {
            owner.roles().delete_role(c, f).await.unwrap();
        }
        for _ in 0..40 {
            let _ = client.members().open(c).await;
            let _ = client.roles().load_access(c).await;
            let a = client.state().borrow().roles.access_of(c);
            if a.loaded && a.manage_roles && a.kick_members && a.top == 4 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!("ada's access with her role");
    });

    let cfg = ada.cfg.clone();
    let root = cfg
        .data_dir
        .parent()
        .and_then(|d| d.parent())
        .unwrap()
        .to_path_buf();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root), ada.kc.clone());
    launch.shipping = false;
    launch.resume = false;
    launch.handoff = Some(Rc::new(client));
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    let w = gpui::VisualContext::window_handle(vcx).window_id();
    let pump = |vcx: &mut gpui::VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
    };
    for _ in 0..5 {
        pump(vcx);
    }
    // The redesigned page is long (display, then four permission groups) and scrolls: a tall window draws all of it
    // inside the window, so a click reaches the Kick and Manage channels switches.
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(3000.0)));
    app.update_in(vcx, |a, window, cx| {
        a.open_route(
            &Route::ServerSettings {
                community: c,
                section: Some(ServerSection::Roles),
            },
            window,
            cx,
        );
    });
    let until = |vcx: &mut gpui::VisualTestContext,
                 what: &str,
                 done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let deadline = std::time::Instant::now() + within;
        loop {
            pump(vcx);
            if done(vcx) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{what} (status {:?}, kick {:?}/{:?})",
                vcx.update(|_, cx| status(w, cx)),
                seen(w, vcx, "perm-kick"),
                seen(w, vcx, "perm-kick-on")
            );
        }
    };
    let click = |vcx: &mut gpui::VisualTestContext, selector: &'static str| {
        let at = seen(w, vcx, selector).unwrap_or_else(|| panic!("{selector} is drawn"));
        // A settings row's switch sits at its right end (12px padding, then the 36px track): click it, not the label.
        let target = if selector.starts_with("perm-") || selector.starts_with("role-opt-") {
            gpui::point(at.right() - gpui::px(30.0), at.center().y)
        } else {
            at.center()
        };
        vcx.simulate_click(target, gpui::Modifiers::none());
    };
    until(vcx, "the roles section with New role", &|vcx| {
        seen(w, vcx, "role-new").is_some()
    });

    // I-E1: two clicks in a row (the second before the first answered: no task runs between them) make one role.
    let at = seen(w, vcx, "role-new").unwrap().center();
    vcx.update(|window, cx| {
        for _ in 0..2 {
            let (button, modifiers) = (gpui::MouseButton::Left, gpui::Modifiers::none());
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: at,
                    modifiers,
                    button,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position: at,
                    modifiers,
                    button,
                    click_count: 1,
                }),
                cx,
            );
        }
    });
    let name = t("serverSettings.roles.newName");
    let created = tf("roles.editor.created", &[("name", name)]);
    // The redesigned page draws the permission groups as accordions, Moderation (Kick) closed: open them all.
    until(vcx, "the role is created and opened", &|vcx| {
        vcx.update(|_, cx| status(w, cx)) == Some((created.clone(), false))
            && seen(w, vcx, "roles-expand-all").is_some()
    });
    click(vcx, "roles-expand-all");
    until(vcx, "the permission groups are open", &|vcx| {
        seen(w, vcx, "perm-kick").is_some()
    });
    std::thread::sleep(Duration::from_secs(1));
    let made = rt.block_on(async {
        owner.roles().load_access(c).await.unwrap();
        world::wait_for(&owner, within, "the new role", |s| {
            s.roles.roles_of(c).iter().any(|r| r.name == name)
        })
        .await
    });
    let new_roles: Vec<_> = made
        .roles
        .roles_of(c)
        .iter()
        .filter(|r| r.name == name)
        .cloned()
        .collect();
    assert_eq!(new_roles.len(), 1, "one click, one role: {new_roles:?}");
    let new_id = new_roles[0].id;

    // I-E2: Kick (she holds it) switches on and saves through the section's queue.
    click(vcx, "perm-kick");
    // The redesigned page says a saved permission on its own row ("Saved" in the row's status slot), not in the
    // section's line.
    use dilla_client::features::roles::perm::PermKey;
    use dilla_desktop::screens::members::roles::row_key;
    use dilla_desktop_ui::components::settings::row::RowStatus;
    let row_status = |vcx: &mut gpui::VisualTestContext, key: PermKey| {
        vcx.update(|_, cx| {
            dilla_desktop::screens::settings_status::status(w, row_key(&new_id, key), cx)
        })
    };
    until(vcx, "Kick on and its row saved", &|vcx| {
        seen(w, vcx, "perm-kick-on").is_some()
            && matches!(row_status(vcx, PermKey::Kick), RowStatus::Saved { .. })
    });
    rt.block_on(async {
        for _ in 0..40 {
            owner.roles().load_access(c).await.unwrap();
            let s = owner.state().borrow().clone();
            if s.roles
                .roles_of(c)
                .iter()
                .any(|r| r.id == new_id && r.allow & perm::KICK_MEMBERS != 0)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!("the owner sees the new role given kick");
    });

    // A bit she lacks stays locked: the click sends nothing and its row stays idle.
    click(vcx, "perm-manageChannels");
    for _ in 0..10 {
        pump(vcx);
    }
    assert!(seen(w, vcx, "perm-manageChannels").is_some());
    assert!(seen(w, vcx, "perm-manageChannels-on").is_none());
    assert!(matches!(
        row_status(vcx, PermKey::ManageChannels),
        RowStatus::Idle
    ));
    rt.block_on(async {
        owner.roles().load_access(c).await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
    });
    let s = owner.state().borrow().clone();
    let role = s.roles.roles_of(c).iter().find(|r| r.id == new_id).cloned();
    assert!(
        role.is_some_and(|r| r.allow & perm::MANAGE_CHANNELS == 0),
        "nothing was sent for a locked bit"
    );
    owner.stop();
    drop(app);
}

/// Role display options (2026-12-12), through the shipping window against a real dillad: a manager holding "vip" (not
/// shown separately) opens Server settings > Roles > vip. The member list has no group for vip; a click on the editor's
/// "show separately" box saves a hoist patch, the box shows as checked, and the list now has a group headed by vip with
/// her in it, with no restart. A second click takes the group away again.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_role_shown_separately_gets_its_own_member_list_section(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::members::{GroupKind, member_groups};
    use dilla_client::features::roles::perm;
    use dilla_desktop::router::{Route, ServerSection};
    use dilla_desktop::screens::members::roles::status;
    use std::rc::Rc;
    use support::world;

    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let within = Duration::from_secs(30);
    let host = world::start_host("role-display-ui", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let (olof, ada) = rt.block_on(async {
        let olof = world::sign_up(&host, &invite, "olof", "Olof", "role-display-ui").await;
        let ada = world::sign_up(&host, &invite, "ada", "Ada", "role-display-ui").await;
        (olof, ada)
    });
    let c = CommunityId(world::community(&host, &olof, "crew", &[&ada]));
    world::clear_session(&olof);
    world::clear_session(&ada);
    let owner = rt.block_on(world::start(&olof));
    let client = rt.block_on(world::start(&ada));
    let vip = rt.block_on(async {
        world::wait_for(&owner, within, "the member list", |s| {
            s.members.get(&c).is_some_and(|m| m.len() == 2)
        })
        .await;
        owner.roles().load_access(c).await.unwrap();
        // vip ranks below mods, the role that lets her manage roles.
        let vip = owner
            .roles()
            .create_role(c, "vip", 0x5A_A8E6, false, false, perm::VIEW_CHANNEL)
            .await
            .unwrap();
        let mods = owner
            .roles()
            .create_role(
                c,
                "mods",
                0,
                false,
                false,
                perm::VIEW_CHANNEL | perm::MANAGE_ROLES,
            )
            .await
            .unwrap();
        for role in [vip, mods] {
            owner
                .roles()
                .grant_role(c, UserId(ada.user_id), role)
                .await
                .unwrap();
        }
        for _ in 0..40 {
            let _ = client.members().open(c).await;
            let _ = client.roles().load_access(c).await;
            let a = client.state().borrow().roles.access_of(c);
            let holds = client
                .state()
                .borrow()
                .members
                .get(&c)
                .is_some_and(|m| m.iter().any(|m| m.role_ids.contains(&vip)));
            if a.loaded && a.manage_roles && holds {
                return vip;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!("ada's access and her vip role");
    });
    // The member list's groups, as the list draws them: the role headings of the groups that have people in them.
    let headings = |client: &dilla_client::Client| -> Vec<(Vec<u8>, usize)> {
        let s = client.state().borrow().clone();
        let owner_id = s.communities.iter().find(|x| x.id == c).unwrap().owner;
        member_groups(
            s.members.get(&c).unwrap(),
            s.roles.roles_of(c),
            owner_id,
            s.account.user_id,
            Some(&|user| dilla_client::features::members::is_online(&s, c, user)),
        )
        .into_iter()
        .filter(|g| g.kind == GroupKind::Role && !g.members.is_empty())
        .map(|g| (g.role.unwrap().id.to_vec(), g.members.len()))
        .collect()
    };
    assert_eq!(headings(&client), vec![], "no group for vip yet");

    let cfg = ada.cfg.clone();
    let root = cfg
        .data_dir
        .parent()
        .and_then(|d| d.parent())
        .unwrap()
        .to_path_buf();
    cx.update(dilla_desktop::install);
    let mut launch = dilla_desktop::app::Launch::live(Some(root), ada.kc.clone());
    launch.shipping = false;
    launch.resume = false;
    let client = Rc::new(client);
    launch.handoff = Some(client.clone());
    let (app, vcx) =
        cx.add_window_view(move |window, cx| dilla_desktop::app::AppView::new(launch, window, cx));
    let w = gpui::VisualContext::window_handle(vcx).window_id();
    let pump = |vcx: &mut gpui::VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
    };
    for _ in 0..5 {
        pump(vcx);
    }
    app.update_in(vcx, |a, window, cx| {
        a.open_route(
            &Route::ServerSettings {
                community: c,
                section: Some(ServerSection::Roles),
            },
            window,
            cx,
        );
    });
    let until = |vcx: &mut gpui::VisualTestContext,
                 what: &str,
                 done: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let deadline = std::time::Instant::now() + within;
        loop {
            pump(vcx);
            if done(vcx) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{what} (status {:?})",
                vcx.update(|_, cx| status(w, cx))
            );
        }
    };
    let click = |vcx: &mut gpui::VisualTestContext, selector: &'static str| {
        let at = seen(w, vcx, selector).unwrap_or_else(|| panic!("{selector} is drawn"));
        // A settings row's switch sits at its right end (12px padding, then the 36px track): click it, not the label.
        let target = if selector.starts_with("perm-") || selector.starts_with("role-opt-") {
            gpui::point(at.right() - gpui::px(30.0), at.center().y)
        } else {
            at.center()
        };
        vcx.simulate_click(target, gpui::Modifiers::none());
    };
    until(vcx, "the roles section", &|vcx| {
        seen(w, vcx, "role-new").is_some()
    });
    // Open vip (the editor opens the top role, mods, first).
    vcx.update(|_, cx| dilla_desktop::screens::members::roles::select_role(w, vip, cx));
    until(vcx, "both boxes, enabled and unchecked", &|vcx| {
        seen(w, vcx, "role-opt-hoist").is_some() && seen(w, vcx, "role-opt-mentionable").is_some()
    });

    click(vcx, "role-opt-hoist");
    until(vcx, "the box checked", &|vcx| {
        seen(w, vcx, "role-opt-hoist-on").is_some()
    });
    let mut shown = Vec::new();
    for _ in 0..80 {
        pump(vcx);
        shown = headings(&client);
        if !shown.is_empty() {
            break;
        }
    }
    assert_eq!(
        shown,
        vec![(vip.to_vec(), 1)],
        "vip has its own section, with her in it"
    );

    click(vcx, "role-opt-hoist-on");
    let mut gone = false;
    for _ in 0..80 {
        pump(vcx);
        if headings(&client).is_empty() && seen(w, vcx, "role-opt-hoist").is_some() {
            gone = true;
            break;
        }
    }
    assert!(gone, "switching it off takes the section away again");
    owner.stop();
    drop(app);
}

/// T28 parity review I3: every server-settings fixture's viewer is offered the route's section (registry.ts
/// `visible`), so neither side falls back to another section (the b world of moderation-log drew Members).
#[test]
fn every_server_settings_fixture_reaches_its_section() {
    use dilla_client::state::server_admin::access_in;
    use dilla_desktop::router::Route;
    use dilla_desktop::screens::server_settings::model::nav_sections;
    for name in ["members", "roles", "self-roles", "bans", "moderation-log"] {
        for b in ["", "-b"] {
            let name = format!("server-settings/{name}{b}");
            let f = load(&name);
            let Route::ServerSettings {
                community,
                section: Some(section),
            } = f.route
            else {
                panic!("{name}: not a server settings section route");
            };
            let offered = nav_sections(&access_in(&f.state, community));
            assert!(
                offered.contains(&section),
                "{name}: the viewer is not offered {} ({:?})",
                section.id(),
                offered.iter().map(|s| s.id()).collect::<Vec<_>>()
            );
        }
    }
}

macro_rules! parity {
    ($($test:ident => $name:literal $(, $why:literal)?;)*) => {$(
        #[test]
        $(#[ignore = $why])?
        fn $test() {
            assert_screen(&fixture_path($name))
                .unwrap_or_else(|e| panic!("{} differs from its web reference: {e}", $name));
        }
    )*};
}

parity! {
    parity_members_pane => "members/pane";
    parity_members_pane_b => "members/pane-b";
    parity_members_profile_card => "members/profile-card";
    parity_members_profile_card_b => "members/profile-card-b";
    parity_members_context_menu => "members/context-menu";
    parity_members_context_menu_b => "members/context-menu-b";
    parity_members_moderation_dialog => "members/moderation-dialog";
    parity_members_moderation_dialog_b => "members/moderation-dialog-b";
    parity_server_settings_members => "server-settings/members";
    parity_server_settings_members_b => "server-settings/members-b";
    parity_server_settings_roles => "server-settings/roles";
    parity_server_settings_roles_b => "server-settings/roles-b";
    parity_server_settings_bans => "server-settings/bans";
    parity_server_settings_bans_b => "server-settings/bans-b";
    parity_server_settings_moderation_log => "server-settings/moderation-log";
    parity_server_settings_moderation_log_b => "server-settings/moderation-log-b";
}

/// Server settings -> Self-service roles (settings redesign Task 19, superseding Task 18's check lists): the roles
/// members can give themselves are a card of switch rows, one per approvable role, named by the role; no fieldset is
/// drawn.
#[test]
fn self_roles_draw_switch_rows() {
    let mut app = Driver::launch_fixture(&fixture_path("server-settings/self-roles"), None, &[]);
    let group = app.wait_for("self-roles-approve", Duration::from_secs(60));
    assert!(group.height > 0.0, "the offer group is drawn");
    // The fixture's one approvable role is `crew`: one switch row, and only it, inside the offer group.
    let tree = app.a11y_tree();
    let (top, bottom) = (f64::from(group.y), f64::from(group.y + group.height));
    let inside: Vec<_> = tree
        .by_role("Switch")
        .filter(|n| {
            n.bounds
                .is_some_and(|b| b[1] >= top && b[1] + b[3] <= bottom)
        })
        .collect();
    assert_eq!(inside.len(), 1, "one switch row in the offer group");
    assert_eq!(inside[0].name(), Some("crew"), "named for its role");
    assert!(
        app.element("self-roles-fieldset").is_none(),
        "no browser-style fieldset"
    );
}

/// The self-roles worlds approve roles for self-service (the GPUI-only `self_service`), so their Role panel draws the
/// per-role reaction rows of `docs/design/settings-redesign/shots/server-06-selfroles.png`; a world approving none drew
/// the panel with no reaction row at all.
#[test]
fn the_self_roles_fixtures_approve_roles_for_the_panel() {
    for name in ["server-settings/self-roles", "server-settings/self-roles-b"] {
        let f = load(name);
        let c = f.state.communities[0].id;
        let approved = f.state.roles.self_roles.get(&c).map_or(0, Vec::len);
        assert!(approved >= 1, "{name}: {approved} approved");
        // SelfRolesSection.tsx `panelEnabled`: a ready installation (state 3) with the Roles capability (4), and a Bot
        // channel to post the panel in.
        let bot = f.state.bot_admin.installation.get(&c);
        assert!(
            bot.is_some_and(|i| i.state == 3 && i.capabilities & 4 != 0),
            "{name}: a ready Bot with Roles"
        );
        let channels = f
            .state
            .bot
            .catalogs
            .get(&c)
            .and_then(|k| k.bot_channels.clone())
            .unwrap_or_default();
        assert!(!channels.is_empty(), "{name}: a Bot channel");
    }
}

/// GPUI-only references (`native/`): the web's frame of these two worlds shows the browser's own fieldset, check boxes
/// and `<select>`, which the desktop app does not draw (Decision D19); the frame is the app's, compared with
/// `native/server-settings-self-roles(-b)-2x.png`.
fn shoot_self_roles(fixture: &str, golden: &str) {
    dilla_parity::screen::assert_native_screen(&fixture_path(fixture), golden, |_| {})
        .unwrap_or_else(|e| panic!("{golden} differs from its golden shot: {e}"));
}

#[test]
fn parity_server_settings_self_roles() {
    shoot_self_roles("server-settings/self-roles", "server-settings-self-roles");
}

#[test]
fn parity_server_settings_self_roles_b() {
    shoot_self_roles(
        "server-settings/self-roles-b",
        "server-settings-self-roles-b",
    );
}

/// role-palette.ts `signalPalette` (Package 10b): a role whose colour is none of the six swatches (one set by the web's
/// older twelve-colour palette, or by another client) keeps it as a seventh swatch named "current colour", so opening
/// the editor neither hides nor changes it; a swatch colour and no colour list the six alone.
#[test]
fn custom_colour_is_listed() {
    use dilla_client::features::members::signal_palette;
    let custom = 0x12_A594;
    let palette = signal_palette(custom);
    assert_eq!(palette.len(), 7);
    assert_eq!(palette.last(), Some(&(custom, "custom")));
    assert_eq!(
        dilla_desktop::strings::t("roles.color.custom"),
        "current colour"
    );
    assert_eq!(signal_palette(0x5A_A8E6).len(), 6);
    assert_eq!(signal_palette(0).len(), 6);
    // Every swatch has its name, so a colour is never told by sight alone.
    for (_, key) in signal_palette(custom) {
        assert!(!dilla_desktop::strings::t(&format!("roles.color.{key}")).is_empty());
    }
}

/// Task 9 (Jonas, 2026-11-26: "it should be rounded but you see blue sticking out the edges"): in the shipping frame of
/// `members/profile-card` the card's top-left corner, one pixel in, is not the band's colour (the band follows the round
/// edge), while one pixel in under the corner it is.
#[test]
fn the_profile_card_s_corner_shows_no_band() {
    let mut app = Driver::launch_fixture(&fixture_path("members/profile-card"), None, &[]);
    app.wait_for("member-Björn", Duration::from_secs(60));
    app.click("member-Björn");
    app.wait_idle();
    let card = app.wait_for("members-profile-card", Duration::from_secs(10));
    app.wait_idle();
    let shot = app.screenshot();
    // The headless frame is drawn at scale 2.
    let at = |x: f32, y: f32| {
        let p = shot.get_pixel(((card.x + x) * 2.0) as u32, ((card.y + y) * 2.0) as u32);
        [i32::from(p[0]), i32::from(p[1]), i32::from(p[2])]
    };
    let delta = |a: [i32; 3], b: [i32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap_or(0);
    let band = at(2.0, 20.0);
    let corner = at(1.0, 1.0);
    assert!(
        delta(corner, band) > 24,
        "the corner is the band's colour: {corner:?} vs {band:?}"
    );
}

/// Task 9: the profile card closes as ProfileCard.tsx's popover does (a press outside, Escape wherever the focus is, the
/// keyboard's close ×, its actions), and Message and Compare open their views (MemberCardHost.tsx `onAction`).
mod card {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dilla_client::state::dms::{DM_KIND_PAIR, DmState, DmSummary};
    use dilla_client::state::members::Presence as Wire;
    use dilla_client::state::trust::TrustSummary;
    use dilla_client::state::{
        AppState, ChannelGroupState, ChannelId, Community, CommunityId, Member, UserId,
    };
    use dilla_desktop::router::Route;
    use dilla_desktop::screens::dms::{self, Nav};
    use dilla_desktop::screens::members;
    use dilla_desktop::slots::SlotCx;
    use gpui::{
        Context, FocusHandle, InteractiveElement, IntoElement, Modifiers, MouseButton,
        ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, WindowId, div,
        point, px,
    };

    const C: CommunityId = CommunityId([7; 16]);
    const ME: UserId = UserId([1; 16]);
    const ADA: UserId = UserId([2; 16]);
    const DM: ChannelId = ChannelId([5; 16]);

    fn state() -> Arc<AppState> {
        let mut s = AppState::default();
        s.account.user_id = Some(ME);
        s.communities.push(Community {
            id: C,
            name: "crew".into(),
            owner: ME,
            policy_version: 0,
        });
        let member = |id: UserId, name: &str| Member {
            user_id: id,
            username: name.to_lowercase(),
            display: name.into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        s.members
            .insert(C, vec![member(ME, "Olof"), member(ADA, "Ada")]);
        s.people.presence.insert(
            C,
            [(ME, Wire::Online), (ADA, Wire::Online)]
                .into_iter()
                .collect(),
        );
        s.dms = DmState {
            list: Some(vec![DmSummary {
                id: DM,
                kind: DM_KIND_PAIR,
                members: vec![ME, ADA],
                deleted: Vec::new(),
                group: ChannelGroupState::Unsupported,
            }]),
            ..DmState::default()
        };
        s.trust.contacts.push(TrustSummary {
            user_id: ADA,
            name: "Ada".into(),
            shared: true,
            umk: "01".repeat(32),
            first_seen: 1,
            verified: false,
            changed_umk: None,
            unlisted: false,
            removed_in: Vec::new(),
            blocked: None,
        });
        Arc::new(s)
    }

    const HERE: Route = Route::Channel {
        community: C,
        channel: None,
    };

    /// The route the pane is drawn for, when it is not [`HERE`].
    struct Where(Route);

    impl gpui::Global for Where {}

    struct Host {
        elsewhere: FocusHandle,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let route = cx.try_global::<Where>().map_or(HERE, |w| w.0.clone());
            let pane = members::pane(&route, window, cx);
            div()
                .size_full()
                .flex()
                .child(
                    div()
                        .id("elsewhere")
                        .track_focus(&self.elsewhere)
                        .debug_selector(|| "test-elsewhere".into())
                        .flex_1()
                        .h_full(),
                )
                .child(div().w(px(240.)).h_full().children(pane))
        }
    }

    type Went = Rc<RefCell<Vec<Nav>>>;

    fn host(cx: &mut TestAppContext) -> (&mut VisualTestContext, WindowId, Went, FocusHandle) {
        host_with(cx, state())
    }

    fn host_with(
        cx: &mut TestAppContext,
        world: Arc<AppState>,
    ) -> (&mut VisualTestContext, WindowId, Went, FocusHandle) {
        cx.update(dilla_desktop::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let elsewhere = cx.update(|cx| cx.focus_handle());
        let held = elsewhere.clone();
        let (_, vcx) = cx.add_window_view(move |_, _| Host { elsewhere: held });
        let went: Went = Rc::default();
        let log = went.clone();
        let w = vcx.update(|window, cx| {
            let w = window.window_handle().window_id();
            members::sync(
                w,
                &SlotCx {
                    state: world,
                    community: Some(C),
                    ..SlotCx::default()
                },
                cx,
            );
            dms::set_navigator(w, Rc::new(move |nav, _, _| log.borrow_mut().push(nav)), cx);
            window.refresh();
            w
        });
        vcx.run_until_parked();
        (vcx, w, went, elsewhere)
    }

    fn row(cx: &mut VisualTestContext, user: UserId) -> gpui::Point<gpui::Pixels> {
        drawn(cx, user).expect("the member's row")
    }

    /// Where a member's row is, when it is drawn: one far out of sight is not.
    fn drawn(cx: &mut VisualTestContext, user: UserId) -> Option<gpui::Point<gpui::Pixels>> {
        let selector: &'static str =
            Box::leak(format!("member-row-{}", user.hex()).into_boxed_str());
        cx.debug_bounds(selector).map(|b| b.center())
    }

    fn click(cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    fn open(cx: &mut VisualTestContext) -> bool {
        cx.debug_bounds("members-profile-card").is_some()
    }

    fn open_ada(cx: &mut VisualTestContext) {
        let at = row(cx, ADA);
        click(cx, at);
        assert!(open(cx), "a click on the row opens the card");
    }

    /// The head stays, the rows scroll under it, and the row the keyboard goes to is inside the body.
    #[gpui::test]
    fn a_long_list_scrolls_under_its_head(cx: &mut TestAppContext) {
        let (cx, _, _, _) = host_with(cx, Arc::new(with_crowd()));
        let body = cx.debug_bounds("members-body").expect("the body");
        let first = row(cx, ADA);
        assert!(body.contains(&first));
        // After the pane's close button the list is one tab stop: its first row, then End and Home.
        for _ in 0..2 {
            cx.update(|window, cx| window.focus_next(cx));
        }
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("members-body"), Some(body));
        let last = row(cx, UserId([69; 16]));
        assert!(body.contains(&last), "{last:?} in {body:?}");
        let first_now = drawn(cx, ADA);
        assert!(
            first_now.is_none_or(|at| !body.contains(&at)),
            "the first row went up"
        );
        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(row(cx, ADA), first);
        // People who come before the keyboard's row push it down: it is brought back.
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        let more = (100..110u8).map(|n| (UserId([n; 16]), format!("Bo {n}")));
        come(cx, with_people(&with_crowd(), more));
        let last = row(cx, UserId([69; 16]));
        assert!(body.contains(&last), "{last:?} in {body:?}");
    }

    /// A row that was clicked has the focus too, and nobody who comes undoes what the wheel did.
    #[gpui::test]
    fn who_clicked_a_row_and_scrolled_stays_where_they_are(cx: &mut TestAppContext) {
        let (cx, _, _, _) = host_with(cx, Arc::new(with_crowd()));
        let body = cx.debug_bounds("members-body").expect("the body");
        // The card opens and closes again.
        for _ in 0..2 {
            let at = row(cx, ADA);
            click(cx, at);
        }
        assert!(!open(cx));
        let wheel = |cx: &mut VisualTestContext, y: f32| {
            cx.simulate_event(gpui::ScrollEvent {
                position: body.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(y))),
                ..gpui::ScrollEvent::default()
            });
            cx.run_until_parked();
        };
        wheel(cx, -500.0);
        let away = row(cx, ADA);
        assert!(!body.contains(&away), "scrolled away by hand");
        // They come before the row that was clicked: it moves down, and is not brought back.
        let more = (100..110u8).map(|n| (UserId([n; 16]), format!("Aa {n}")));
        come(cx, with_people(&with_crowd(), more));
        assert!(!body.contains(&row(cx, ADA)), "people came");
    }

    /// The list's server is `world` now.
    fn come(cx: &mut VisualTestContext, world: AppState) {
        cx.update(|window, cx| {
            members::sync(
                window.window_handle().window_id(),
                &SlotCx {
                    state: Arc::new(world),
                    community: Some(C),
                    ..SlotCx::default()
                },
                cx,
            );
        });
        for _ in 0..3 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
    }

    /// `s` with these people, online.
    fn with_people(s: &AppState, people: impl Iterator<Item = (UserId, String)>) -> AppState {
        let mut s = s.clone();
        for (id, name) in people {
            let ada = s.members[&C][1].clone();
            s.members.get_mut(&C).unwrap().push(Member {
                user_id: id,
                display: name,
                ..ada
            });
            let here = s.people.presence.get_mut(&C).unwrap();
            here.insert(id, Wire::Online);
        }
        s
    }

    /// Sixty people more than the window has room for.
    fn with_crowd() -> AppState {
        let people = (10..70u8).map(|n| (UserId([n; 16]), format!("Person {n}")));
        with_people(&state(), people)
    }

    /// A screen reader's press on a row that is scrolled away opens that person's card.
    #[gpui::test]
    fn a_screen_reader_opens_the_card_of_a_row_out_of_sight(cx: &mut TestAppContext) {
        use gpui::accesskit::{Action, ActionRequest, TreeId};
        let (cx, _, _, _) = host_with(cx, Arc::new(with_crowd()));
        let body = cx.debug_bounds("members-body").expect("the body");
        let last = drawn(cx, UserId([69; 16]));
        assert!(last.is_none_or(|at| !body.contains(&at)));
        cx.update(|window, _| window.activate_a11y_for_test());
        cx.run_until_parked();
        cx.update(|window, cx| {
            let tree = window.a11y_tree_update().expect("a tree");
            let mut nodes = tree.nodes.iter();
            let row = nodes.find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Person 69")));
            let request = ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: row.expect("the row").0,
                data: None,
            };
            window.a11y_action_for_test(request, cx);
        });
        cx.run_until_parked();
        assert!(open(cx), "the card is open");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!open(cx));
        let back = cx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("a tree");
            let on = tree.nodes.iter().find(|(id, _)| *id == tree.focus);
            on.and_then(|(_, n)| n.label().map(str::to_owned))
        });
        assert!(back.is_some_and(|l| l.starts_with("Person 69")));
    }

    /// The name of the row with the keyboard.
    fn on(cx: &mut VisualTestContext) -> String {
        cx.update(|window, _| window.activate_a11y_for_test());
        cx.run_until_parked();
        cx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("a tree");
            let on = tree.nodes.iter().find(|(id, _)| *id == tree.focus);
            let name = on.and_then(|(_, n)| n.label().map(str::to_owned));
            name.unwrap_or_default()
        })
    }

    /// The list with the crowd, its keyboard on the first row.
    fn crowd_with_keyboard(cx: &mut TestAppContext) -> &mut VisualTestContext {
        let (cx, _, _, _) = host_with(cx, Arc::new(with_crowd()));
        cx.update(|window, _| window.activate_window());
        for _ in 0..2 {
            cx.update(|window, cx| window.focus_next(cx));
        }
        cx.run_until_parked();
        cx
    }

    /// Two people of one name are two rows to a screen reader.
    #[gpui::test]
    fn two_people_of_one_name_are_two_rows(cx: &mut TestAppContext) {
        let twins = [30u8, 31].map(|n| (UserId([n; 16]), "Kim".to_owned()));
        let world = with_people(&state(), twins.into_iter());
        let (cx, _, _, _) = host_with(cx, Arc::new(world));
        cx.update(|window, _| window.activate_a11y_for_test());
        cx.run_until_parked();
        let rows = cx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("a tree");
            let kims = |(_, n): &&(_, gpui::accesskit::Node)| n.label() == Some("Kim, online");
            tree.nodes.iter().filter(kims).count()
        });
        assert_eq!(rows, 2);
    }

    /// Another server's list, or another channel's, starts at its top.
    #[gpui::test]
    fn another_list_starts_at_its_top(cx: &mut TestAppContext) {
        const D: CommunityId = CommunityId([8; 16]);
        let mut world = with_crowd();
        let mut other = world.communities[0].clone();
        other.id = D;
        world.communities.push(other);
        world.members.insert(D, world.members[&C].clone());
        let here = world.people.presence[&C].clone();
        world.people.presence.insert(D, here);
        let (cx, _, _, _) = host_with(cx, Arc::new(world));
        let first = row(cx, ADA);
        let body = cx.debug_bounds("members-body").expect("the body");
        cx.simulate_event(gpui::ScrollEvent {
            position: body.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-500.0))),
            ..gpui::ScrollEvent::default()
        });
        cx.run_until_parked();
        assert_ne!(row(cx, ADA), first);
        cx.update(|window, cx| {
            cx.set_global(Where(Route::Channel {
                community: D,
                channel: None,
            }));
            window.refresh();
        });
        cx.run_until_parked();
        assert_eq!(row(cx, ADA), first);
    }

    /// The channel changes while the keyboard is on a row: the new list starts at its top, and so does the keyboard.
    #[gpui::test]
    fn the_keyboard_starts_at_the_top_of_another_list(cx: &mut TestAppContext) {
        const D: CommunityId = CommunityId([8; 16]);
        let mut world = with_crowd();
        let mut other = world.communities[0].clone();
        other.id = D;
        world.communities.push(other);
        // Person 69 is the last here and in the middle there; Person 68 is not there.
        let more = (100..160u8).map(|n| (UserId([n; 16]), format!("Zoe {n}")));
        let there = with_people(&with_crowd(), more);
        for leaver in [None, Some(UserId([69; 16]))] {
            let mut world = world.clone();
            let mut members = there.members[&C].clone();
            members.retain(|m| Some(m.user_id) != leaver);
            world.members.insert(D, members);
            let here = there.people.presence[&C].clone();
            world.people.presence.insert(D, here);
            let (cx, _, _, _) = host_with(cx, Arc::new(world));
            cx.update(|window, cx| {
                window.activate_window();
                cx.set_global(Where(HERE));
                window.focus_next(cx);
                window.focus_next(cx);
            });
            cx.run_until_parked();
            let first = row(cx, ADA);
            cx.simulate_keystrokes("end");
            cx.run_until_parked();
            assert!(on(cx).starts_with("Person 69"), "{}", on(cx));
            cx.update(|window, cx| {
                cx.set_global(Where(Route::Channel {
                    community: D,
                    channel: None,
                }));
                window.refresh();
            });
            for _ in 0..3 {
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
            }
            assert!(on(cx).starts_with("Ada"), "{leaver:?}: {}", on(cx));
            assert_eq!(row(cx, ADA), first, "{leaver:?}");
        }
    }

    /// A list that is to have the keyboard and has nobody in it yet takes it when the people are there, unless the
    /// keyboard went elsewhere meanwhile.
    #[gpui::test]
    fn the_keyboard_waits_for_a_list_that_is_still_empty(cx: &mut TestAppContext) {
        let unread = || {
            let mut s = with_crowd();
            s.members.clear();
            s.people.presence.clear();
            s
        };
        for leave in [false, true] {
            // The list is asked for before its people are read.
            let (cx, w, _, elsewhere) = host_with(cx, Arc::new(unread()));
            cx.update(|window, _| window.activate_window());
            // The host's list is the server's: it goes by that id.
            cx.update(|_, cx| members::take_focus(w, ChannelId(C.0), cx));
            come(cx, unread());
            assert_ne!(on(cx), "Ada, online");
            if leave {
                cx.update(|window, cx| window.focus(&elsewhere, cx));
            }
            come(cx, with_crowd());
            assert_eq!(on(cx) == "Ada, online", !leave, "asked for: {}", on(cx));
            let kept = cx.update(|window, _| elsewhere.is_focused(window));
            assert_eq!(kept, leave);
            // The people of the list with the keyboard are read again.
            let cx = crowd_with_keyboard(cx);
            cx.simulate_keystrokes("end");
            cx.run_until_parked();
            come(cx, unread());
            if leave {
                cx.update(|window, cx| window.focus_next(cx));
                cx.run_until_parked();
                assert_eq!(on(cx), "close members");
            }
            come(cx, with_crowd());
            assert_eq!(on(cx) == "Ada, online", !leave, "read again: {}", on(cx));
        }
    }

    /// The wheel took the row with the keyboard out of sight; people come and go above it. The keyboard stays with its
    /// person, the list stays where the wheel left it, and the next key goes on from there. No screen reader is there,
    /// so the other rows out of sight are not.
    #[gpui::test]
    fn people_come_and_go_above_a_row_out_of_sight(cx: &mut TestAppContext) {
        let aron = (UserId([200; 16]), "Aron".to_owned());
        let came = with_people(&with_crowd(), std::iter::once(aron));
        let mut went = with_crowd();
        let stays = |m: &Member| !(10..30u8).contains(&m.user_id.0[0]);
        went.members.get_mut(&C).unwrap().retain(stays);
        for (world, what) in [(came, "came"), (went, "went")] {
            let cx = crowd_with_keyboard(cx);
            cx.simulate_keystrokes("end up up");
            cx.run_until_parked();
            let body = cx.debug_bounds("members-body").expect("the body");
            cx.simulate_event(gpui::ScrollEvent {
                position: body.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(100_000.0))),
                ..gpui::ScrollEvent::default()
            });
            cx.simulate_mouse_move(body.center(), None, Modifiers::none());
            cx.run_until_parked();
            let first = row(cx, ADA);
            assert!(body.contains(&first));
            come(cx, world);
            assert_eq!(row(cx, ADA), first, "{what}: the list stays");
            assert!(drawn(cx, UserId([67; 16])).is_some(), "{what}");
            assert!(drawn(cx, UserId([66; 16])).is_none(), "{what}");
            cx.simulate_keystrokes("up");
            cx.run_until_parked();
            let at = row(cx, UserId([66; 16]));
            assert!(body.contains(&at), "{what}: {at:?}");
            assert!(on(cx).starts_with("Person 66"), "{what}: {}", on(cx));
        }
    }

    /// macOS and Windows build the tree before any reader asks, so there everybody is always in it, and in the tree a
    /// reader is handed when it comes.
    #[gpui::test]
    fn who_is_out_of_sight_is_in_the_tree_a_reader_is_handed(cx: &mut TestAppContext) {
        let (cx, _, _, _) = host_with(cx, Arc::new(with_crowd()));
        cx.update(|window, _| window.build_a11y_before_activation_for_test());
        cx.run_until_parked();
        let last = drawn(cx, UserId([69; 16]));
        assert_eq!(last, None, "a name in the tree, and no more");
        let people = cx.update(|window, _| {
            let tree = window.a11y_tree_for_activation();
            let name = |(_, n): &&(_, gpui::accesskit::Node)| {
                n.label().is_some_and(|l| l.starts_with("Person "))
            };
            tree.nodes.iter().filter(name).count()
        });
        assert_eq!(people, 60);
    }

    /// Of a server of a thousand the rows in sight are drawn and a few beside them, and the row with the keyboard. To a
    /// screen reader everybody is there.
    #[gpui::test]
    fn only_the_rows_in_sight_are_drawn(cx: &mut TestAppContext) {
        let id = |n: u16| {
            let mut id = [77; 16];
            id[..2].copy_from_slice(&n.to_be_bytes());
            UserId(id)
        };
        let people = (0..1000u16).map(|n| (id(n), format!("Person {n:04}")));
        let world = with_people(&state(), people);
        let (cx, _, _, _) = host_with(cx, Arc::new(world));
        let body = cx.debug_bounds("members-body").expect("the body");
        let drawn = |cx: &mut VisualTestContext| {
            let all = (0..1000u16).filter(|n| {
                let row = format!("member-row-{}", id(*n).hex());
                cx.debug_bounds(Box::leak(row.into_boxed_str())).is_some()
            });
            all.collect::<Vec<_>>()
        };
        let window = cx.update(|window, _| window.viewport_size().height);
        let most = (window / px(44.0)) as usize + 12;
        let at_top = drawn(cx);
        assert!(at_top.len() <= most, "{} rows", at_top.len());
        assert_eq!(at_top[..5], [0, 1, 2, 3, 4]);
        // Every row that is in sight is there, wherever the list was scrolled to.
        for y in [-3000.0, -17_017.0, -100_000.0, 9000.0] {
            cx.simulate_event(gpui::ScrollEvent {
                position: body.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(y))),
                ..gpui::ScrollEvent::default()
            });
            cx.run_until_parked();
            let rows = drawn(cx);
            assert!(rows.len() <= most + 1, "{y}: {} rows", rows.len());
            let tops: Vec<_> = rows.iter().map(|n| row(cx, id(*n)).y).collect();
            let seen = tops
                .iter()
                .filter(|y| **y > body.top() && **y < body.bottom());
            let whole = (body.size.height / px(44.0)) as usize;
            assert!(seen.count() >= whole - 1, "{y}: {tops:?}");
        }
        for _ in 0..2 {
            cx.update(|window, cx| window.focus_next(cx));
        }
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        assert!(body.contains(&row(cx, id(999))), "End goes to the last");
        cx.simulate_keystrokes("up up");
        cx.run_until_parked();
        assert!(on(cx).starts_with("Person 0997"), "{}", on(cx));
        cx.run_until_parked();
        let names = cx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("a tree");
            let person = |(_, n): &&(_, gpui::accesskit::Node)| {
                n.label().is_some_and(|l| l.starts_with("Person "))
                    && n.role() == gpui::accesskit::Role::Button
            };
            tree.nodes.iter().filter(person).count()
        });
        assert_eq!(names, 1000);
    }

    /// Most people go while the list is scrolled to its end: its new end is there at the first draw.
    #[gpui::test]
    fn a_list_that_gets_shorter_is_never_empty(cx: &mut TestAppContext) {
        let many = (0..200u8).filter(|n| *n > 5);
        let many = many.map(|n| (UserId([n; 16]), format!("Person {n:03}")));
        let (cx, _, _, _) = host_with(cx, Arc::new(with_people(&state(), many)));
        let body = cx.debug_bounds("members-body").expect("the body");
        cx.simulate_event(gpui::ScrollEvent {
            position: body.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-100_000.0))),
            ..gpui::ScrollEvent::default()
        });
        cx.run_until_parked();
        let fewer = (6..60u8).map(|n| (UserId([n; 16]), format!("Person {n:03}")));
        let fewer = SlotCx {
            state: Arc::new(with_people(&state(), fewer)),
            community: Some(C),
            ..SlotCx::default()
        };
        cx.update(|window, cx| {
            members::sync(window.window_handle().window_id(), &fewer, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let last = drawn(cx, UserId([59; 16]));
        assert!(last.is_some_and(|at| body.contains(&at)), "{last:?}");
    }

    /// The person with the keyboard leaves: it goes to the one who took their place, or to the last.
    #[gpui::test]
    fn the_keyboard_goes_to_the_neighbour_of_who_left(cx: &mut TestAppContext) {
        let cx = crowd_with_keyboard(cx);
        let gone = |ids: &[u8]| {
            let mut s = with_crowd();
            let left = |m: &Member| !ids.contains(&m.user_id.0[0]);
            s.members.get_mut(&C).unwrap().retain(left);
            s
        };
        for _ in 0..5 {
            cx.simulate_keystrokes("down");
            cx.run_until_parked();
        }
        assert!(on(cx).starts_with("Person 13"), "{}", on(cx));
        come(cx, gone(&[13]));
        assert!(on(cx).starts_with("Person 14"), "{}", on(cx));
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        come(cx, gone(&[13, 69]));
        assert!(on(cx).starts_with("Person 68"), "{}", on(cx));
        cx.simulate_keystrokes("up");
        assert!(on(cx).starts_with("Person 67"), "{}", on(cx));
    }

    /// Home on the first row and End on the last bring that row back when the wheel took it away.
    #[gpui::test]
    fn a_key_brings_its_row_back(cx: &mut TestAppContext) {
        let cx = crowd_with_keyboard(cx);
        let body = cx.debug_bounds("members-body").expect("the body");
        for (key, who, y) in [("home", ADA, -900.0), ("end", UserId([69; 16]), 900.0)] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            cx.simulate_event(gpui::ScrollEvent {
                position: body.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(y))),
                ..gpui::ScrollEvent::default()
            });
            cx.run_until_parked();
            assert!(!body.contains(&row(cx, who)), "{key}: scrolled away");
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            assert!(body.contains(&row(cx, who)), "{key}");
        }
    }

    /// The people are read at last while the keyboard is on "Try again": it goes to the list.
    #[gpui::test]
    fn the_keyboard_goes_from_try_again_to_the_list(cx: &mut TestAppContext) {
        let mut unread = (*state()).clone();
        unread.people.presence.clear();
        cx.update(|cx| cx.set_global(members::FailingReads::default()));
        let (cx, _, _, _) = host_with(cx, Arc::new(unread));
        for _ in 0..2 {
            cx.update(|window, cx| window.focus_next(cx));
        }
        assert_eq!(on(cx), "Try again");
        come(cx, (*state()).clone());
        assert!(on(cx).starts_with("Ada"), "{}", on(cx));
    }

    /// The list with the keyboard loses its people, and then they cannot be read: the keyboard is on "Try again".
    #[gpui::test]
    fn the_keyboard_goes_to_try_again_when_the_people_are_lost(cx: &mut TestAppContext) {
        let mut unread = with_crowd();
        unread.members.clear();
        unread.people.presence.clear();
        for loading_first in [false, true] {
            cx.update(|cx| cx.has_global::<members::FailingReads>())
                .then(|| cx.update(|cx| cx.remove_global::<members::FailingReads>()));
            let cx = crowd_with_keyboard(cx);
            if loading_first {
                come(cx, unread.clone());
                assert_eq!(on(cx), "Loading members…");
            }
            cx.update(|_, cx| cx.set_global(members::FailingReads::default()));
            come(cx, unread.clone());
            assert_eq!(on(cx), "Try again", "{loading_first}");
            come(cx, with_crowd());
            assert_eq!(on(cx), "Ada, online", "{loading_first}");
        }
    }

    /// The people read failed: the list says so, a draw does not ask again, "Try again" does.
    #[gpui::test]
    fn try_again_reads_at_once(cx: &mut TestAppContext) {
        let mut unread = (*state()).clone();
        unread.people.presence.clear();
        cx.update(|cx| cx.set_global(members::FailingReads::default()));
        let asked = |cx: &mut VisualTestContext| {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            cx.update(|_, cx| cx.global::<members::FailingReads>().0)
        };
        let (cx, _, _, _) = host_with(cx, Arc::new(unread));
        assert_eq!(asked(cx), 1);
        assert_eq!(asked(cx), 1);
        assert!(cx.debug_bounds("members-trouble").is_some());
        let retry = cx.debug_bounds("members-retry").expect("Try again");
        click(cx, retry.center());
        assert_eq!(asked(cx), 2);
        assert_eq!(asked(cx), 2);
        assert!(cx.debug_bounds("members-trouble").is_some(), "still said");
    }

    /// Beside a stage the rest is missing; beside a text channel nothing is there. Both say so while the server's members
    /// are unknown too, with "Try again".
    #[gpui::test]
    fn each_list_has_its_sentence_for_a_failed_read(cx: &mut TestAppContext) {
        let voice = dilla_client::state::channels::Channel {
            id: ChannelId([20; 16]),
            community_id: C,
            kind: 1,
            mode: 0,
            name: "Lounge".to_owned(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::None,
            private: false,
        };
        let stage = Route::Channel {
            community: C,
            channel: Some(voice.id),
        };
        cx.update(|cx| cx.set_global(members::FailingReads::default()));
        for unknown in [false, true] {
            for (route, says) in [
                (HERE, "Could not load members. Dilla keeps trying."),
                (
                    stage.clone(),
                    "Couldn’t load the rest of the server. Dilla keeps trying.",
                ),
            ] {
                let mut unread = (*state()).clone();
                unread.channels = vec![voice.clone()];
                unread.people.presence.clear();
                if unknown {
                    unread.members.clear();
                }
                cx.update(|cx| cx.set_global(Where(route)));
                let (cx, _, _, _) = host_with(cx, Arc::new(unread));
                assert!(retry_button(cx).is_some(), "{says}");
                let alerts = cx.update(|window, _| {
                    let tree = window.a11y_tree_update().expect("accessibility is on");
                    let alerts = tree.nodes.iter().map(|(_, n)| n);
                    let alerts = alerts.filter(|n| n.role() == gpui::accesskit::Role::Alert);
                    let said: Vec<String> = alerts
                        .filter_map(|n| n.label().map(str::to_owned))
                        .collect();
                    said
                });
                assert_eq!(alerts, [says], "members unknown: {unknown}");
            }
        }
    }

    /// The middle of the Try again button, as the accessibility tree has it.
    fn retry_button(cx: &mut VisualTestContext) -> Option<gpui::Point<gpui::Pixels>> {
        cx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.draw(cx).clear(cx);
        });
        cx.update(|window, _| {
            let scale = f64::from(window.scale_factor());
            let label = dilla_desktop::strings::t("settingsRedesign.state.retry");
            let tree = window.a11y_tree_update().expect("accessibility is on");
            let (_, node) = tree.nodes.iter().find(|(_, n)| {
                n.role() == gpui::accesskit::Role::Button && n.label() == Some(label)
            })?;
            let at = node.bounds()?;
            let middle = |a: f64, b: f64| px(((a + b) / 2. / scale) as f32);
            Some(point(middle(at.x0, at.x1), middle(at.y0, at.y1)))
        })
    }

    /// The list beside a channel: a read that failed is said there, with a retry; a list that is there stays.
    #[gpui::test]
    fn members_that_cannot_be_read_say_so(cx: &mut TestAppContext) {
        let mut unread = (*state()).clone();
        // What is held is from before the last ready.
        unread.connection.readies += 1;
        let (cx, w, _, _) = host_with(cx, Arc::new(unread));
        let fail = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| members::fail_read_for_tests(w, "people", C, "E_NETWORK", cx));
            cx.run_until_parked();
        };
        let shown = |cx: &mut VisualTestContext| cx.debug_bounds("members-trouble").is_some();
        assert!(!shown(cx), "it loads");
        fail(cx);
        let said = cx.debug_bounds("members-trouble").expect("it says so");
        let pane = cx.debug_bounds("test-elsewhere").unwrap().right();
        assert!(
            said.left() >= pane && said.size.width <= px(240.),
            "in the pane"
        );
        let button = retry_button(cx).expect("a retry");
        assert!(said.contains(&button));
        click(cx, button);
        assert!(!shown(cx), "asked again");
        fail(cx);
        cx.update(|_, cx| {
            let ctx = SlotCx {
                state: state(),
                community: Some(C),
                ..SlotCx::default()
            };
            members::sync(w, &ctx, cx);
            cx.refresh_windows();
        });
        cx.run_until_parked();
        assert!(!shown(cx));
        open_ada(cx);
    }

    #[gpui::test]
    fn a_press_outside_closes_the_member_card(cx: &mut TestAppContext) {
        let (cx, _, _, _) = host(cx);
        open_ada(cx);
        cx.simulate_mouse_down(point(px(4.), px(4.)), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert!(!open(cx), "a press outside closes it");
    }

    #[gpui::test]
    fn escape_closes_the_member_card_wherever_the_focus_is(cx: &mut TestAppContext) {
        let (cx, _, _, elsewhere) = host(cx);
        open_ada(cx);
        // The focus moved on (not by a press, which would close the card itself).
        cx.update(|window, cx| window.focus(&elsewhere, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!open(cx), "Escape closes it");
    }

    #[gpui::test]
    fn a_second_click_on_the_open_row_closes_the_card_once(cx: &mut TestAppContext) {
        let (cx, _, _, _) = host(cx);
        open_ada(cx);
        let at = row(cx, ADA);
        click(cx, at);
        assert!(
            !open(cx),
            "the second click closes it, and does not open it again"
        );
        click(cx, at);
        assert!(open(cx), "a third opens it");
    }

    #[gpui::test]
    fn message_closes_the_card_and_opens_the_dm(cx: &mut TestAppContext) {
        let (cx, _, went, _) = host(cx);
        open_ada(cx);
        let at = cx
            .debug_bounds("profile-action-message")
            .expect("Message")
            .center();
        click(cx, at);
        assert!(!open(cx), "Message closes the card");
        assert_eq!(*went.borrow(), vec![Nav::Dm(DM)]);
    }

    /// Batch 4 (T15): a card offers Block on another person (Unblock once they are blocked), and none on one's own.
    #[gpui::test]
    fn block_is_offered_on_others_never_on_yourself(cx: &mut TestAppContext) {
        let (cx, _, _, _) = host(cx);
        open_ada(cx);
        assert!(
            cx.debug_bounds("profile-action-block").is_some(),
            "Block on Ada"
        );
        assert!(cx.debug_bounds("profile-action-unblock").is_none());
        let at = row(cx, ME);
        click(cx, at);
        assert!(open(cx), "a click on the own row opens the own card");
        assert!(
            cx.debug_bounds("profile-action-block").is_none()
                && cx.debug_bounds("profile-action-unblock").is_none(),
            "never on oneself"
        );
    }

    /// A blocked person's card offers Unblock in place of Block.
    #[gpui::test]
    fn a_blocked_persons_card_offers_unblock(cx: &mut TestAppContext) {
        let mut blocked = (*state()).clone();
        blocked.blocked.insert(ADA);
        let (cx, _, _, _) = host_with(cx, Arc::new(blocked));
        open_ada(cx);
        assert!(
            cx.debug_bounds("profile-action-unblock").is_some(),
            "Unblock on a blocked Ada"
        );
        assert!(cx.debug_bounds("profile-action-block").is_none());
    }

    #[gpui::test]
    fn compare_closes_the_card_and_opens_the_comparison(cx: &mut TestAppContext) {
        let (cx, w, _, _) = host(cx);
        open_ada(cx);
        let at = cx
            .debug_bounds("profile-action-compare")
            .expect("Compare")
            .center();
        click(cx, at);
        assert!(!open(cx), "Compare closes the card");
        let (shown, user) = cx.update(|_, cx| {
            let m = dms::compare::model_in(w, cx);
            (m.open, m.user)
        });
        assert!(shown, "the comparison is open");
        assert_eq!(user, Some(ADA));
    }

    /// The pointer far from the list (bottom left): what a keyboard open must not follow.
    fn pointer_away(cx: &mut VisualTestContext) {
        let h = cx.update(|window, _| window.viewport_size().height);
        cx.simulate_mouse_move(point(px(4.), h - px(4.)), None, Modifiers::none());
        cx.run_until_parked();
    }

    /// Ada's row bounds, and the list's tab stop focused on it (Tab into the pane from nowhere: its head's close ×,
    /// then the list, whose stop is its first row, Ada's).
    fn focus_ada_row(cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
        for _ in 0..2 {
            cx.update(|window, cx| window.focus_next(cx));
            cx.run_until_parked();
        }
        let selector: &'static str =
            Box::leak(format!("member-row-{}", ADA.hex()).into_boxed_str());
        cx.debug_bounds(selector).expect("Ada's row")
    }

    fn card(cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
        cx.debug_bounds("members-profile-card").expect("the card")
    }

    fn activate(cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
    }

    /// Final review R4b: Enter on a row opens the card beside that row (the row's laid-out bounds), wherever the pointer
    /// was left.
    #[gpui::test]
    fn a_keyboard_opened_card_sits_beside_its_row_not_at_the_pointer(cx: &mut TestAppContext) {
        let (cx, _, _, _) = host(cx);
        pointer_away(cx);
        let row = focus_ada_row(cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let card = card(cx);
        assert_eq!(
            card.top(),
            row.top(),
            "level with its row: {card:?} / {row:?}"
        );
        assert!(
            card.right() <= row.left() || card.left() >= row.right(),
            "beside the row, not over it: {card:?} / {row:?}"
        );
    }

    /// Final review R4b and R4c: Profile from the person menu the keyboard opened places the card at the row, and
    /// closing it gives the focus back to the row (the menu item that opened it is gone).
    #[gpui::test]
    fn profile_from_the_keyboard_menu_sits_at_the_row_and_gives_the_focus_back_to_it(
        cx: &mut TestAppContext,
    ) {
        let (cx, _, _, _) = host(cx);
        pointer_away(cx);
        let row = focus_ada_row(cx);
        let row_focus = cx
            .update(|window, cx| window.focused(cx))
            .expect("the row has the focus");
        cx.simulate_keystrokes("shift-f10");
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("menu-item-profile").is_some(),
            "the person menu"
        );
        // Profile is the menu's first item, where the focus starts.
        activate(cx);
        let card = card(cx);
        assert!(
            card.top() <= row.bottom() && card.bottom() >= row.top(),
            "at the row: {card:?} / {row:?}"
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!open(cx));
        assert!(
            cx.update(|window, _| row_focus.is_focused(window)),
            "the focus is back on the row"
        );
    }

    /// Final review R4e: a DM that could not be opened says so (the command error toast with its code) instead of
    /// nothing; one that opened is gone to.
    #[gpui::test]
    fn a_dm_that_could_not_be_opened_says_so(cx: &mut TestAppContext) {
        let (cx, w, went, _) = host(cx);
        cx.update(|window, cx| {
            members::dm_opened(
                w,
                Ok(Err(dilla_client::ClientError::Sync("E_TEST_DM".into()))),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| dilla_desktop_ui::components::toast::current(cx))
                .as_deref(),
            Some(
                dilla_desktop::strings::tf("shell.banner.commandError", &[("code", "E_TEST_DM")])
                    .as_str()
            )
        );
        assert!(went.borrow().is_empty(), "nowhere to go");
        cx.update(|window, cx| members::dm_opened(w, Ok(Ok(DM)), window, cx));
        cx.run_until_parked();
        assert_eq!(*went.borrow(), vec![Nav::Dm(DM)]);
    }

    #[gpui::test]
    fn the_card_takes_the_focus_and_tab_reaches_its_keyboard_close(cx: &mut TestAppContext) {
        let (cx, w, went, elsewhere) = host(cx);
        open_ada(cx);
        let (root, items) = cx
            .update(|_, cx| members::card_focus_for_tests(w, cx))
            .expect("the card's focus");
        let first = items[0].clone();
        let close = items.last().cloned().expect("the close");
        assert!(
            cx.update(|window, _| first.is_focused(window)),
            "Message has the focus"
        );
        // Shift+Tab from the first button wraps to the last: the close ×.
        cx.simulate_keystrokes("shift-tab");
        cx.run_until_parked();
        assert!(
            cx.update(|window, _| close.is_focused(window)),
            "the × has it"
        );
        // Tab from the × wraps back into the card.
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        assert!(
            cx.update(|window, cx| root.contains_focused(window, cx)),
            "Tab stays inside"
        );
        cx.simulate_keystrokes("shift-tab");
        cx.run_until_parked();
        assert!(cx.update(|window, _| close.is_focused(window)));
        // A keyboard activation is the key's down and up (the vendored GPUI's activation patch).
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
        assert!(!open(cx), "the × closes it");
        assert!(went.borrow().is_empty(), "and does nothing else");
        // The focus goes back to the row it was opened from, not elsewhere.
        assert!(
            cx.update(|window, cx| window.focused(cx).is_some() && !elsewhere.is_focused(window))
        );
    }
}

/// Wire 9, GPUI-only references (`native/members-pictures`, `native/members-profile-card-picture`): the members pane and the
/// sidebar's voice list over pictures (Ada, the viewer, idle with her dot over her picture, the others offline as in every
/// parity world, so the pane's online count is the sidebar's one; Lin has no picture and draws her initials; Mira speaks, so
/// her ring is round her picture), and Björn's profile card with his picture and no `WEB` client tag
/// (`fixture::devices::DESKTOP_ONLY`). The pictures are generated patterns the fixture names.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_members_pictures() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("members/pictures"),
        "members-pictures",
        |app| {
            for sim in ["media mira", "media bjorn", "speaking mira"] {
                let reply = app.request(&format!("voice-sim {sim}"));
                assert_eq!(reply, "ok", "voice-sim {sim}: {reply}");
            }
        },
    )
    .unwrap_or_else(|e| panic!("members/pictures differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_members_profile_card_picture() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("members/profile-card-picture"),
        "members-profile-card-picture",
        |app| app.click("member-Björn"),
    )
    .unwrap_or_else(|e| panic!("members/profile-card-picture differs from its golden shot: {e}"));
}

/// A GPUI-only reference (`native/members-profile-card-native`, the docs' profile card): Björn's card as the native app
/// draws it, with no `WEB` client tag (the web reference's world names the shooter's browser; `fixture::devices`).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_members_profile_card() {
    dilla_parity::screen::assert_native_screen(
        &fixture_path("members/profile-card-native"),
        "members-profile-card-native",
        |app| app.click("member-Björn"),
    )
    .unwrap_or_else(|e| panic!("members/profile-card-native differs from its golden shot: {e}"));
}
