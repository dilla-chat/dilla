//! Task 17: Members, Bans and Moderation log (README §4). Members: a search field and the count, groups by role and
//! presence ("Crew — 2"), every row with a visible `⋯` ("Actions for {name}") that opens the person menu, whose
//! moderation items read Warn, Kick and Ban. Bans: search and count, standard rows, Unban (an accent confirm), loading
//! and could-not-load states. Moderation log: Automatic, Manual and Voice as a segmented choice (the first loads on
//! open), a table (When, Member, Action, By, Reason), per-kind empty states and the footnote.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::state::bot_admin::{ModerationCase, ModerationPage};
use dilla_client::state::members::{BanSummary, Member, Presence};
use dilla_client::state::roles::{CommunityAccess, RoleSummary};
use dilla_client::state::{AppState, UserId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::members::modlog::Source;
use dilla_desktop::strings::{t, tf};
use gpui::{TestAppContext, VisualTestContext};

use crate::frame_app::{focused, lone_server_view, press, redraw, server_with, type_into};
use crate::support::{COMMUNITY, click_node, says, tree_now};

// ---- helpers ----

const ME: UserId = UserId([9; 16]);
const SVEN: UserId = UserId([3; 16]);
const MIRA: UserId = UserId([4; 16]);
const LOKI: UserId = UserId([5; 16]);
const CREW: [u8; 16] = [21; 16];

fn member(user: UserId, name: &str, roles: Vec<[u8; 16]>) -> Member {
    Member {
        user_id: user,
        username: name.to_lowercase(),
        display: name.into(),
        kind: 0,
        role_ids: roles,
        status_msg: String::new(),
        bio: String::new(),
    }
}

/// Midgard, owned by the viewer (Ada): Ada and Sven in the hoisted Crew role, Mira online without one, and Loki offline.
fn midgard() -> AppState {
    let mut s = server_with(CommunityAccess {
        loaded: true,
        owner: true,
        administrator: true,
        manage_community: true,
        manage_roles: true,
        kick_members: true,
        ban_members: true,
        moderate_members: true,
        view_audit_log: true,
        top: u32::MAX,
        everyone_id: Some([0; 16]),
        ..CommunityAccess::default()
    });
    s.account.username = "ada".into();
    s.communities[0].owner = ME;
    s.roles.roles.insert(
        COMMUNITY,
        vec![
            RoleSummary {
                id: [0; 16],
                name: "@everyone".into(),
                color: 0,
                position: 0,
                hoist: false,
                mentionable: false,
                allow: 0,
                deny: 0,
                members: 0,
            },
            RoleSummary {
                id: CREW,
                name: "Crew".into(),
                color: 0x5AA8E6,
                position: 2,
                hoist: true,
                mentionable: false,
                allow: 0,
                deny: 0,
                members: 2,
            },
        ],
    );
    s.members.insert(
        COMMUNITY,
        vec![
            member(ME, "Ada", vec![CREW]),
            member(SVEN, "Sven", vec![CREW]),
            member(MIRA, "Mira", vec![]),
            member(LOKI, "Loki", vec![]),
        ],
    );
    let presence: HashMap<UserId, Presence> = [
        (ME, Presence::Online),
        (SVEN, Presence::Online),
        (MIRA, Presence::Online),
        (LOKI, Presence::Offline),
    ]
    .into_iter()
    .collect();
    s.people.presence.insert(COMMUNITY, presence);
    s
}

fn open(
    cx: &mut TestAppContext,
    section: ServerSection,
    state: AppState,
) -> &mut VisualTestContext {
    let (_view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(section), state);
    redraw(vcx);
    vcx
}

/// The names Tab reaches, in order, from the top of the window (stops when the walk comes round).
fn tab_walk(vcx: &mut VisualTestContext) -> Vec<String> {
    let mut walk: Vec<String> = Vec::new();
    for _ in 0..60 {
        press(vcx, "tab");
        if let Some((_, n)) = focused(vcx) {
            if walk.contains(&n) {
                break;
            }
            walk.push(n);
        }
    }
    walk
}

fn window_of(vcx: &mut VisualTestContext) -> gpui::WindowId {
    vcx.update(|window, _| window.window_handle().window_id())
}

fn actions_for(name: &str) -> String {
    tf("settingsRedesign.row.actions", &[("name", name)])
}

// ---- Members ----

/// The search field (Search members) and the count beside it; typing narrows both.
#[gpui::test]
fn members_search_and_count_line(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    let tree = tree_now(vcx);
    assert!(tree.has("TextInput", t("settingsRedesign.members.search")));
    assert!(says(
        &tree,
        &tf("settingsRedesign.members.count.other", &[("n", "4")])
    ));
    type_into(vcx, t("settingsRedesign.members.search"), "sv");
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.members.count.one")));
    assert!(tree.has("Button", &actions_for("Sven")));
    assert!(!tree.has("Button", &actions_for("Mira")));
}

/// Groups by role and presence, each headed "{role} — {n}".
#[gpui::test]
fn members_grouped_by_role_with_counts(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    let tree = tree_now(vcx);
    let group = |role: &str, n: &str| {
        tf(
            "settingsRedesign.members.group",
            &[("role", role), ("n", n)],
        )
    };
    assert!(says(&tree, &group("Crew", "2")), "the hoisted role");
    assert!(says(&tree, &group(t("layout.members.online"), "1")));
    assert!(says(&tree, &group(t("layout.members.offline"), "1")));
    assert!(says(
        &tree,
        &tf("settingsRedesign.members.intro", &[("server", "Midgard")])
    ));
    assert!(vcx.debug_bounds(UNKNOWN).is_none());
}

/// The card of those whose presence is not known.
const UNKNOWN: &str = "settings-card-members-group-unknown-card-0";

/// Somebody whose presence is not known is no longer among the offline: their row stands last, under no heading.
#[gpui::test]
fn who_is_not_known_stands_under_no_heading(cx: &mut TestAppContext) {
    let mut state = midgard();
    let there = state.people.presence.get_mut(&COMMUNITY).unwrap();
    there.remove(&LOKI);
    let vcx = open(cx, ServerSection::Members, state);
    let tree = tree_now(vcx);
    assert!(says(&tree, "Loki"));
    assert!(!says(&tree, t("presence.offline")));
    let one = |role| {
        tf(
            "settingsRedesign.members.group",
            &[("role", role), ("n", "1")],
        )
    };
    assert!(!says(&tree, &one(t("layout.members.offline"))));
    let heading = "settings-heading-members-group-unknown";
    assert!(vcx.debug_bounds(heading).is_none());
    assert!(vcx.debug_bounds(UNKNOWN).is_some());
}

/// Tab reaches "Actions for Sven"; Enter opens the menu, Down goes to Kick and Enter opens the kick confirm. A right
/// click on the row opens the same menu.
#[gpui::test]
fn member_menu_reachable_by_keyboard(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    let target = actions_for("Sven");
    let mut reached = false;
    for _ in 0..40 {
        press(vcx, "tab");
        if focused(vcx).is_some_and(|(_, n)| n == target) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches {target:?}");
    press(vcx, "enter");
    let kick = t("settingsRedesign.members.menu.kick");
    let mut on_kick = false;
    for _ in 0..12 {
        press(vcx, "down");
        if focused(vcx).is_some_and(|(_, n)| n == kick) {
            on_kick = true;
            break;
        }
    }
    assert!(on_kick, "Down reaches Kick");
    press(vcx, "enter");
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        &tf("mod.kick.title", &[("name", "Sven"), ("server", "Midgard")])
    ));
    press(vcx, "escape");
    redraw(vcx);

    // The right click on the row: the same items.
    let tree = tree_now(vcx);
    let row = tree
        .nodes
        .iter()
        .find(|n| n.name() == Some("Sven") && n.focus)
        .map(crate::support::centre_of)
        .expect("Sven's row");
    vcx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: gpui::point(gpui::px(row.0), gpui::px(row.1)),
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    vcx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Right,
        position: gpui::point(gpui::px(row.0), gpui::px(row.1)),
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
    });
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(tree.has("MenuItem", kick), "the right click's menu");
}

/// The menu's moderation items read Warn, Kick and Ban; the ban dialog's field is "Reason (optional)" and the timeout's
/// select is "Length", with "Clear the timeout".
#[gpui::test]
fn menu_items_read_warn_kick_ban(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    click_node(vcx, "Button", &actions_for("Sven"));
    redraw(vcx);
    let tree = tree_now(vcx);
    for key in [
        "settingsRedesign.members.menu.warn",
        "settingsRedesign.members.menu.kick",
        "settingsRedesign.members.menu.ban",
    ] {
        assert!(tree.has("MenuItem", t(key)), "{key}");
    }
    click_node(vcx, "MenuItem", t("settingsRedesign.members.menu.ban"));
    redraw(vcx);
    assert!(tree_now(vcx).has("TextInput", t("settingsRedesign.bans.reason")));
    press(vcx, "escape");
    redraw(vcx);
    click_node(vcx, "Button", &actions_for("Sven"));
    redraw(vcx);
    click_node(vcx, "MenuItem", t("mod.timeout.menu"));
    redraw(vcx);
    let tree = tree_now(vcx);
    let length = tree
        .find("ComboBox", t("settingsRedesign.timeout.length"))
        .expect("the Length select");
    let _ = length;
    click_node(vcx, "ComboBox", t("settingsRedesign.timeout.length"));
    redraw(vcx);
    assert!(says(&tree_now(vcx), t("settingsRedesign.timeout.clear")));
}

/// README §7 rule 2: a confirm one click undoes is accent (Warn, Timeout, and Unban below); Kick and Ban are danger.
#[gpui::test]
fn moderation_confirms_take_the_tone_of_what_they_do(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    for (item, tone) in [
        (t("settingsRedesign.members.menu.warn"), "accent"),
        (t("mod.timeout.menu"), "accent"),
        (t("settingsRedesign.members.menu.kick"), "danger"),
        (t("settingsRedesign.members.menu.ban"), "danger"),
    ] {
        click_node(vcx, "Button", &actions_for("Sven"));
        redraw(vcx);
        click_node(vcx, "MenuItem", item);
        redraw(vcx);
        let selector: &'static str =
            Box::leak(format!("confirm-tone-mod-dialog-{tone}").into_boxed_str());
        assert!(vcx.debug_bounds(selector).is_some(), "{item}: {tone}");
        press(vcx, "escape");
        redraw(vcx);
    }
}

/// The prototype's identity tags: the owner's row says "Owner", the viewer's "You" (Ada is both).
#[gpui::test]
fn member_rows_tag_the_owner_and_you(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.identity.role.owner")));
    assert!(says(&tree, t("settingsRedesign.audience.you")));
    let mut tag = |id: UserId, which: &str| {
        let selector: &'static str =
            Box::leak(format!("settings-row-member-{}-{which}", id.hex()).into_boxed_str());
        vcx.debug_bounds(selector).is_some()
    };
    assert!(tag(ME, "tag-warn"), "Owner on Ada's row, in warn");
    assert!(tag(ME, "tag2-neutral"), "and You");
    for tone in ["tag-accent", "tag-neutral", "tag-warn"] {
        assert!(!tag(SVEN, tone), "Sven has no {tone}");
    }
    // Every tag reaches the row's description: "Owner. You. …".
    let description = vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Ada"))
            .and_then(|(_, n)| n.description().map(str::to_owned))
    });
    let description = description.expect("Ada's row is described");
    assert!(
        description.starts_with(&format!(
            "{}. {}",
            t("settingsRedesign.identity.role.owner"),
            t("settingsRedesign.audience.you")
        )),
        "{description:?}"
    );
}

/// A member menu closed without a choice (Escape) forgets where it opened and what had the focus.
#[gpui::test]
fn a_menu_closed_without_a_choice_forgets_its_opener(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    let w = window_of(vcx);
    let openers = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| dilla_desktop::screens::members::menu_openers_for_tests(w, cx))
    };
    click_node(vcx, "Button", &actions_for("Sven"));
    redraw(vcx);
    assert_eq!(openers(vcx), 1, "the open menu holds its opener");
    press(vcx, "escape");
    redraw(vcx);
    assert_eq!(openers(vcx), 0, "Escape drops it");
}

/// A search that matches no one says so; so does one that matches no ban.
#[gpui::test]
fn a_search_that_matches_nothing_says_so(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    type_into(vcx, t("settingsRedesign.members.search"), "zz");
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        &tf("settingsRedesign.members.noMatch", &[("query", "zz")])
    ));
    let mut state = midgard();
    state.people.bans.insert(COMMUNITY, vec![loki_ban()]);
    let vcx = open(cx, ServerSection::Bans, state);
    type_into(vcx, t("settingsRedesign.bans.search"), "zz");
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(says(
        &tree,
        &tf("settingsRedesign.bans.noMatch", &[("query", "zz")])
    ));
    assert!(!tree.has("Button", t("settingsRedesign.bans.unban")));
}

/// No bans and no query: the empty card, never the no-match one.
#[gpui::test]
fn no_bans_without_a_query_is_not_a_no_match(cx: &mut TestAppContext) {
    let mut state = midgard();
    state.people.bans.insert(COMMUNITY, Vec::new());
    let vcx = open(cx, ServerSection::Bans, state);
    let tree = tree_now(vcx);
    let no_match = tf("settingsRedesign.bans.noMatch", &[("query", "")]);
    let opening = no_match.split('“').next().expect("the copy");
    assert!(!opening.is_empty());
    assert!(!says(&tree, opening), "no no-match card");
}

/// The person menu opened from the keyboard on `⋯`: Profile opens the card, and Escape gives the focus back to `⋯`.
#[gpui::test]
fn the_profile_card_returns_the_focus_to_the_actions_button(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    let target = actions_for("Sven");
    for _ in 0..40 {
        press(vcx, "tab");
        if focused(vcx).is_some_and(|(_, n)| n == target) {
            break;
        }
    }
    assert_eq!(focused(vcx).map(|(_, n)| n), Some(target.clone()));
    press(vcx, "enter");
    let profile = t("members.menu.profile");
    for _ in 0..12 {
        if focused(vcx).is_some_and(|(_, n)| n == profile) {
            break;
        }
        press(vcx, "down");
    }
    assert_eq!(focused(vcx).map(|(_, n)| n), Some(profile.to_owned()));
    // A draw while the menu is open (a presence update, say) keeps where it opened and what opened it.
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    redraw(vcx);
    press(vcx, "enter");
    redraw(vcx);
    let w = window_of(vcx);
    assert!(
        vcx.update(|_, cx| dilla_desktop::screens::members::card_focus_for_tests(w, cx))
            .is_some(),
        "the card is open"
    );
    press(vcx, "escape");
    redraw(vcx);
    assert_eq!(focused(vcx).map(|(_, n)| n), Some(target), "back on ⋯");
}

// ---- Bans ----

fn loki_ban() -> BanSummary {
    BanSummary {
        user_id: LOKI,
        name: "Loki".into(),
        reason: "Spam in #general".into(),
        by_user: ME,
        created: 1_799_000_000,
        expires: None,
    }
}

/// Not read yet: a skeleton. A refused read: Could not load, with Try again, which reads again (a skeleton once more).
#[gpui::test]
fn bans_loading_then_could_not_load_with_try_again(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Bans, midgard());
    assert!(says(
        &tree_now(vcx),
        t("settingsRedesign.state.loading.bans")
    ));
    let w = window_of(vcx);
    vcx.update(|_, cx| {
        dilla_desktop::screens::members::fail_read_for_tests(w, "bans", COMMUNITY, "E_NETWORK", cx)
    });
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.state.couldNotLoad.bans")));
    click_node(vcx, "Button", t("settingsRedesign.state.retry"));
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(!says(&tree, t("settingsRedesign.state.couldNotLoad.bans")));
    assert!(says(&tree, t("settingsRedesign.state.loading.bans")));
}

/// The members page the same way: only while there is no list to show, and never while the members themselves are still on
/// their way.
#[gpui::test]
fn members_that_cannot_be_read_say_so(cx: &mut TestAppContext) {
    let failed = t("settingsRedesign.state.couldNotLoad.members");
    let mut unread = midgard();
    unread.people.presence.clear();
    let mut unstructured = unread.clone();
    unstructured.members.clear();
    for (state, says_so) in [(unread, true), (unstructured, false), (midgard(), false)] {
        let vcx = open(cx, ServerSection::Members, state);
        let w = window_of(vcx);
        vcx.update(|_, cx| {
            dilla_desktop::screens::members::fail_read_for_tests(
                w,
                "people",
                COMMUNITY,
                "E_NETWORK",
                cx,
            )
        });
        redraw(vcx);
        assert_eq!(says(&tree_now(vcx), failed), says_so);
        if says_so {
            click_node(vcx, "Button", t("settingsRedesign.state.retry"));
            redraw(vcx);
            assert!(!says(&tree_now(vcx), failed), "asked again");
        }
    }
}

/// The two roles pages wait for reads of the same kind, so they say it too, with the retry.
#[gpui::test]
fn roles_that_cannot_be_read_say_so(cx: &mut TestAppContext) {
    let failed = tf("roles.error.load", &[("code", "E_NETWORK")]);
    let mut state = midgard();
    state.roles.roles.clear();
    state.roles.self_roles.clear();
    for (section, what) in [
        (ServerSection::Roles, "people"),
        (ServerSection::SelfRoles, "self"),
    ] {
        let vcx = open(cx, section, state.clone());
        let w = window_of(vcx);
        vcx.update(|_, cx| {
            dilla_desktop::screens::members::fail_read_for_tests(
                w,
                what,
                COMMUNITY,
                "E_NETWORK",
                cx,
            )
        });
        redraw(vcx);
        assert!(says(&tree_now(vcx), &failed), "{section:?}");
        click_node(vcx, "Button", t("settingsRedesign.state.retry"));
        redraw(vcx);
        assert!(!says(&tree_now(vcx), &failed), "{section:?}");
    }
}

/// A ban is a standard row (the name, then who banned, how long and why); Tab reaches Unban, and Enter opens an accent
/// confirm.
#[gpui::test]
fn unban_is_accent_and_reachable_by_keyboard(cx: &mut TestAppContext) {
    let mut state = midgard();
    state.people.bans.insert(COMMUNITY, vec![loki_ban()]);
    let vcx = open(cx, ServerSection::Bans, state);
    let tree = tree_now(vcx);
    assert!(tree.has("TextInput", t("settingsRedesign.bans.search")));
    assert!(says(&tree, t("settingsRedesign.bans.count.one")));
    assert!(says(&tree, t("settingsRedesign.bans.group")));
    assert!(says(&tree, "Loki"));
    let unban = t("settingsRedesign.bans.unban");
    let mut reached = false;
    for _ in 0..40 {
        press(vcx, "tab");
        if focused(vcx).is_some_and(|(_, n)| n == unban) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches Unban");
    press(vcx, "enter");
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        &tf("admin.bans.unbanTitle", &[("name", "Loki")])
    ));
    assert!(
        vcx.debug_bounds("confirm-tone-mod-dialog-accent").is_some(),
        "an accent confirm"
    );
}

// ---- Moderation log ----

/// What the test Bot answers, by source, and what was asked.
type Asked = Rc<RefCell<Vec<Source>>>;

fn with_pages(vcx: &mut VisualTestContext, pages: HashMap<u8, ModerationPage>) -> Asked {
    let asked: Asked = Rc::default();
    let log = asked.clone();
    let w = window_of(vcx);
    vcx.update(|_, cx| {
        dilla_desktop::screens::members::modlog::set_test_pages(
            w,
            Rc::new(move |source: Source, _after: Option<String>| {
                log.borrow_mut().push(source);
                let key = match source {
                    Source::Automatic => 0,
                    Source::Manual => 1,
                    Source::Voice => 2,
                };
                Ok(pages.get(&key).cloned().unwrap_or(ModerationPage {
                    status: 0,
                    cases: Vec::new(),
                    voice: Vec::new(),
                    next_cursor: None,
                }))
            }),
            cx,
        );
    });
    asked
}

fn timeout_case() -> ModerationCase {
    ModerationCase {
        key: "c1".into(),
        channel_id: String::new(),
        actor_id: SVEN.hex(),
        message_id: String::new(),
        revision: String::new(),
        reason: "Repeated links".into(),
        action: "Timeout".into(),
        excerpt: String::new(),
        received_at: "1799990000".into(),
    }
}

fn open_log(
    cx: &mut TestAppContext,
    pages: HashMap<u8, ModerationPage>,
) -> (&mut VisualTestContext, Asked) {
    let (_view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(ServerSection::Overview), midgard());
    let asked = with_pages(vcx, pages);
    _view.update(vcx, |v, cx| {
        v.request(
            dilla_desktop::screens::settings_host::Dest::Section(
                dilla_desktop::slots::SectionId::Server(ServerSection::ModerationLog),
            ),
            cx,
        )
    });
    redraw(vcx);
    redraw(vcx);
    (vcx, asked)
}

/// Automatic loads on open; the arrows move the choice, and each kind loads as it is chosen.
#[gpui::test]
fn modlog_first_tab_loads_on_open_and_tabs_switch_by_arrows(cx: &mut TestAppContext) {
    let (vcx, asked) = open_log(cx, HashMap::new());
    assert_eq!(
        *asked.borrow(),
        vec![Source::Automatic],
        "the first kind on open"
    );
    let automatic = t("settingsRedesign.modlog.tab.auto");
    let mut reached = false;
    for _ in 0..40 {
        press(vcx, "tab");
        if focused(vcx).is_some_and(|(_, n)| n == automatic) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the chosen kind");
    press(vcx, "right");
    redraw(vcx);
    assert_eq!(*asked.borrow(), vec![Source::Automatic, Source::Manual]);
    press(vcx, "right");
    redraw(vcx);
    assert_eq!(
        *asked.borrow(),
        vec![Source::Automatic, Source::Manual, Source::Voice]
    );
}

/// The table's columns (When, Member, Action, By, Reason) and a case's cells; each kind's own empty state; the
/// footnote.
#[gpui::test]
fn modlog_table_columns_and_empty_states(cx: &mut TestAppContext) {
    let pages = HashMap::from([(
        0,
        ModerationPage {
            status: 0,
            cases: vec![timeout_case()],
            voice: Vec::new(),
            next_cursor: None,
        },
    )]);
    let (vcx, _asked) = open_log(cx, pages);
    let tree = tree_now(vcx);
    for key in ["when", "member", "action", "by", "reason"] {
        assert!(
            tree.has(
                "ColumnHeader",
                t(&format!("settingsRedesign.modlog.col.{key}"))
            ),
            "{key}"
        );
    }
    // The prototype's order: Action, Member, By, Reason, When.
    let x = |key: &str| {
        tree.find(
            "ColumnHeader",
            t(&format!("settingsRedesign.modlog.col.{key}")),
        )
        .and_then(|n| n.bounds)
        .map(|b| b[0])
        .expect("a header")
    };
    let order = ["action", "member", "by", "reason", "when"].map(x);
    assert!(order.windows(2).all(|p| p[0] < p[1]), "{order:?}");
    assert!(tree.has("Cell", "Sven"), "the member");
    assert!(tree.has("Cell", "Timeout"));
    assert!(tree.has("Cell", "Repeated links"));
    assert!(says(&tree, t("settingsRedesign.modlog.footnote")));

    click_node(vcx, "RadioButton", t("settingsRedesign.modlog.tab.manual"));
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        t("settingsRedesign.modlog.empty.manual")
    ));
    click_node(vcx, "RadioButton", t("settingsRedesign.modlog.tab.voice"));
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        t("settingsRedesign.modlog.empty.voice")
    ));
}

// ---- accessibility ----

/// `Tree::lint` clean on the three pages; Tab walks Members in visual order (the search, then each row's actions, top
/// to bottom), Bans (the search, then Unban) and the log (its kinds).
#[gpui::test]
fn members_a11y_lint_clean(cx: &mut TestAppContext) {
    let vcx = open(cx, ServerSection::Members, midgard());
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    let at = |name: &str| walk.iter().position(|n| n == name);
    let search = at(t("settingsRedesign.members.search")).expect("the search");
    let ada = at(&actions_for("Ada")).expect("Ada's actions");
    let sven = at(&actions_for("Sven")).expect("Sven's actions");
    let mira = at(&actions_for("Mira")).expect("Mira's actions");
    let loki = at(&actions_for("Loki")).expect("Loki's actions");
    assert!(
        search < ada && ada < sven && sven < mira && mira < loki,
        "{walk:?}"
    );
}

#[gpui::test]
fn bans_a11y_lint_clean(cx: &mut TestAppContext) {
    let mut state = midgard();
    state.people.bans.insert(COMMUNITY, vec![loki_ban()]);
    let vcx = open(cx, ServerSection::Bans, state);
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    let at = |name: &str| walk.iter().position(|n| n == name);
    let search = at(t("settingsRedesign.bans.search")).expect("the search");
    let unban = at(t("settingsRedesign.bans.unban")).expect("Unban");
    assert!(search < unban, "{walk:?}");
}

#[gpui::test]
fn modlog_a11y_lint_clean(cx: &mut TestAppContext) {
    let pages = HashMap::from([(
        0,
        ModerationPage {
            status: 0,
            cases: vec![timeout_case()],
            voice: Vec::new(),
            next_cursor: None,
        },
    )]);
    let (vcx, _asked) = open_log(cx, pages);
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    assert!(
        walk.iter()
            .any(|n| n == t("settingsRedesign.modlog.tab.auto")),
        "{walk:?}"
    );
}
