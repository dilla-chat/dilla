//! Task 12: Privacy and Safety numbers on the redesign's rows (README §5, §6, §9).
//!
//! Privacy has two groups: "What leaves this device" (GIFs in direct messages, Link previews) and "Blocked people" with
//! its empty card; Unblock acts at once, with no confirm. Safety numbers is its own section: the group "People" with its
//! count, a row per contact with its state as a tag and a "Compare" button whose accessible name keeps the long form,
//! "Compare safety numbers with {name}", and the empty card. The verification flow is unchanged: Compare opens the same
//! comparison dialog. No key ever reaches the accessibility tree.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::state::trust::{TrustState, TrustSummary};
use dilla_client::state::{AppState, Community, CommunityId, Member, UserId};
use dilla_desktop::router::UserSection;
use dilla_desktop::screens::dms::{compare, settings_section};
use dilla_desktop::screens::messages::previews::{PreviewSource, set_test_source};
use dilla_desktop::screens::shell::Clock;
use dilla_desktop::slots::{SectionId, SlotCx};
use dilla_desktop::strings::{t, tf};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px,
};

use crate::frame_app::{focused, press};
use crate::support::{says, tree_now};

fn contact(n: u8, name: &str) -> TrustSummary {
    TrustSummary {
        user_id: UserId([n; 16]),
        name: name.into(),
        shared: true,
        umk: format!("{n:02x}").repeat(32),
        first_seen: 1,
        verified: false,
        changed_umk: None,
        unlisted: false,
        removed_in: Vec::new(),
        blocked: None,
    }
}

fn state_with(contacts: Vec<TrustSummary>) -> AppState {
    AppState {
        trust: TrustState {
            loaded: true,
            contacts,
            ..TrustState::default()
        },
        ..AppState::default()
    }
}

/// Mira and Ada in a server, both blocked (or not).
fn with_blocked(blocked: bool) -> AppState {
    let c = CommunityId([7; 16]);
    let member = |n: u8, name: &str| Member {
        user_id: UserId([n; 16]),
        username: name.to_lowercase(),
        display: name.into(),
        kind: 0,
        role_ids: Vec::new(),
        status_msg: String::new(),
        bio: String::new(),
    };
    let mut state = state_with(Vec::new());
    state.communities.push(Community {
        id: c,
        name: "crew".into(),
        owner: UserId([1; 16]),
        policy_version: 0,
    });
    state
        .members
        .insert(c, vec![member(2, "Mira"), member(3, "Ada")]);
    if blocked {
        state.blocked.insert(UserId([2; 16]));
        state.blocked.insert(UserId([3; 16]));
    }
    state
}

/// A window with one of the area's settings sections and the comparison overlay over it, as the settings host draws them.
struct Host {
    state: Arc<AppState>,
    section: UserSection,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ctx = SlotCx {
            state: self.state.clone(),
            clock: Clock::Local,
            ..SlotCx::default()
        };
        div()
            .id("host")
            .relative()
            .size_full()
            .child(div().w(px(720.0)).child(settings_section(
                SectionId::User(self.section),
                &ctx,
                window,
                cx,
            )))
            .children(compare::compare_overlay(&self.state, window, cx))
    }
}

fn host(cx: &mut TestAppContext, section: UserSection, state: AppState) -> &mut VisualTestContext {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, vcx) = cx.add_window_view(|_, _| Host {
        state: Arc::new(state),
        section,
    });
    vcx.simulate_resize(gpui::size(px(1280.0), px(900.0)));
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
    vcx.run_until_parked();
    vcx
}

/// Every name, value and description the tree holds (`support::tree_now` leaves descriptions out).
fn spoken(vcx: &mut VisualTestContext) -> Vec<String> {
    let _ = tree_now(vcx);
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        update
            .nodes
            .iter()
            .flat_map(|(_, n)| {
                [n.label(), n.value(), n.description()]
                    .into_iter()
                    .flatten()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

fn tab(vcx: &mut VisualTestContext) -> String {
    vcx.update(|window, cx| window.focus_next(cx));
    vcx.run_until_parked();
    focused(vcx).map(|(_, name)| name).unwrap_or_default()
}

/// A preview source whose switch is a cell, as the client's pref is.
struct Switch(Cell<bool>);
struct Src(Rc<Switch>);

impl PreviewSource for Src {
    fn enabled(&self) -> bool {
        self.0.0.get()
    }
    fn set_enabled(&self, on: bool) {
        self.0.0.set(on);
    }
    fn own_host(&self) -> String {
        String::new()
    }
    fn want(
        &self,
        _: String,
    ) -> tokio::sync::watch::Receiver<Option<Option<dilla_client::features::preview::LinkPreview>>>
    {
        tokio::sync::watch::channel(Some(None)).1
    }
}

/// Privacy: the crumb, title and the new intro; its two groups, in order, with Link previews in the first; no contact
/// list any more (it is Safety numbers').
#[gpui::test]
fn privacy_groups_and_intro(cx: &mut TestAppContext) {
    let switch = Rc::new(Switch(Cell::new(false)));
    set_test_source(Some(Rc::new(Src(switch))));
    let vcx = host(cx, UserSection::Privacy, {
        let mut s = with_blocked(false);
        s.trust.contacts = vec![contact(1, "Lin")];
        s
    });
    let tree = tree_now(vcx);
    assert!(
        tree.find("Heading", t("privacy.section")).is_some(),
        "the title"
    );
    assert!(
        says(&tree, t("settingsRedesign.privacy.intro")),
        "the new intro"
    );
    assert!(!says(&tree, t("privacy.body")), "not the old intro");
    let leaves = vcx
        .debug_bounds("settings-heading-privacy-leaves")
        .expect("What leaves this device");
    let blocked = vcx
        .debug_bounds("settings-heading-privacy-blocked")
        .expect("Blocked people");
    assert!(
        leaves.top() < blocked.top(),
        "What leaves this device first"
    );
    assert!(
        tree.find("Heading", t("settingsRedesign.privacy.group.leaves"))
            .is_some()
    );
    assert!(
        tree.find("Heading", t("settingsRedesign.privacy.group.blocked"))
            .is_some()
    );
    let previews = vcx
        .debug_bounds("privacy-link-previews")
        .expect("Link previews");
    assert!(previews.top() > leaves.bottom() && previews.bottom() < blocked.top());
    assert!(
        !says(&tree, &tf("privacy.compare", &[("name", "Lin")])),
        "the contacts are Safety numbers', not Privacy's"
    );
    assert!(vcx.debug_bounds("trust-0").is_none());
    set_test_source(None);
}

/// Link previews is the same `preview.links` pref, through the preview source: the switch turns it on and the row says
/// Saved.
#[gpui::test]
fn link_previews_keeps_preview_links_pref(cx: &mut TestAppContext) {
    let switch = Rc::new(Switch(Cell::new(false)));
    set_test_source(Some(Rc::new(Src(switch.clone()))));
    let vcx = host(cx, UserSection::Privacy, with_blocked(false));
    let tree = tree_now(vcx);
    assert!(
        tree.find("Switch", t("previews.setting")).is_some(),
        "the Link previews switch"
    );
    assert!(!switch.0.get(), "off until turned on");
    let b = vcx
        .debug_bounds("privacy-link-previews-toggle")
        .expect("the switch");
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(switch.0.get(), "the switch reached the pref");
    let status = vcx.update(|window, cx| {
        dilla_desktop::screens::settings_status::status(
            window.window_handle().window_id(),
            (
                SectionId::User(UserSection::Privacy),
                "link-previews".into(),
            ),
            cx,
        )
    });
    match status {
        dilla_desktop_ui::components::settings::row::RowStatus::Saved { label, .. } => {
            assert_eq!(label.as_ref(), t("settingsRedesign.row.saved"))
        }
        _ => panic!("the row says Saved"),
    }
    set_test_source(None);
}

/// Nobody blocked: the empty card's sentence, no rows; a list that could not be read says so instead.
#[gpui::test]
fn blocked_empty_state(cx: &mut TestAppContext) {
    let vcx = host(cx, UserSection::Privacy, with_blocked(false));
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.privacy.blockedEmpty")));
    assert!(vcx.debug_bounds("blocked-empty").is_some());
    assert!(vcx.debug_bounds("blocked-0-unblock").is_none());
    assert!(
        says(&tree, t("block.listBody")),
        "the group's note stays, empty or not"
    );

    let mut unreadable = with_blocked(false);
    unreadable.blocked_unreadable = true;
    let vcx = host(cx, UserSection::Privacy, unreadable);
    let tree = tree_now(vcx);
    assert!(says(&tree, t("block.listUnreadable")));
    assert!(!says(&tree, t("settingsRedesign.privacy.blockedEmpty")));
}

/// Unblock acts at once: no dialog opens, and each person's row is a row of one card, by name.
#[gpui::test]
fn unblock_has_no_confirm(cx: &mut TestAppContext) {
    let vcx = host(cx, UserSection::Privacy, with_blocked(true));
    let tree = tree_now(vcx);
    assert!(tree.find("Label", "Ada").is_some() && tree.find("Label", "Mira").is_some());
    let said = spoken(vcx);
    for handle in ["@ada", "@mira"] {
        assert!(
            said.iter().any(|s| s == handle),
            "the row's hint is the username {handle}"
        );
    }
    let first = vcx
        .debug_bounds("blocked-0-unblock")
        .expect("Unblock on Ada");
    let second = vcx
        .debug_bounds("blocked-1-unblock")
        .expect("Unblock on Mira");
    assert!(first.top() < second.top(), "the rows are in name order");
    assert_eq!(
        second.top() - first.top(),
        vcx.debug_bounds("settings-row-privacy-blocked-1")
            .unwrap()
            .top()
            - vcx
                .debug_bounds("settings-row-privacy-blocked-0")
                .unwrap()
                .top(),
        "one card: the rows are the redesign's"
    );
    vcx.simulate_click(first.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let tree = tree_now(vcx);
    assert!(
        !tree
            .nodes
            .iter()
            .any(|n| matches!(n.role.as_str(), "Dialog" | "AlertDialog")),
        "no confirm"
    );
}

/// Safety numbers: "People" with "{n} people" (or "1 person"), a row per contact named by the name with its state tag,
/// in the order the slice gives; no key anywhere in the tree.
#[gpui::test]
fn safety_numbers_lists_contacts_with_count(cx: &mut TestAppContext) {
    let mut changed = contact(1, "Lin");
    changed.changed_umk = Some("cd".repeat(32));
    let mut verified = contact(2, "Björn");
    verified.verified = true;
    let first_seen = contact(3, "Mira");
    let keys: Vec<String> = [&changed, &verified, &first_seen]
        .iter()
        .flat_map(|c| [Some(c.umk.clone()), c.changed_umk.clone()])
        .flatten()
        .collect();
    let vcx = host(
        cx,
        UserSection::SafetyNumbers,
        state_with(vec![changed, verified, first_seen]),
    );
    let tree = tree_now(vcx);
    assert!(
        tree.find("Heading", t("settingsRedesign.nav.safetyNumbers"))
            .is_some()
    );
    assert!(says(&tree, t("settingsRedesign.safety.intro")));
    assert!(
        tree.find("Heading", t("settingsRedesign.safety.group.people"))
            .is_some()
    );
    assert!(
        says(
            &tree,
            &tf("settingsRedesign.safety.count.other", &[("n", "3")])
        ),
        "3 people"
    );
    let spoken = spoken(vcx);
    for (name, state) in [
        ("Lin", "privacy.state.changed"),
        ("Björn", "privacy.state.verified"),
        ("Mira", "privacy.state.notCompared"),
    ] {
        assert!(tree.find("Label", name).is_some(), "{name}'s row");
        assert!(
            spoken.iter().any(|s| s.contains(t(state))),
            "{name}'s state is said"
        );
    }
    // The state tags, toned: changed in danger, verified in ok, first seen neutral.
    assert!(
        vcx.debug_bounds("settings-row-trust-0-tag-danger")
            .is_some()
    );
    assert!(vcx.debug_bounds("settings-row-trust-1-tag-ok").is_some());
    assert!(
        vcx.debug_bounds("settings-row-trust-2-tag-neutral")
            .is_some()
    );
    let rows: Vec<_> = (0..3)
        .map(|i| {
            vcx.debug_bounds(match i {
                0 => "trust-0",
                1 => "trust-1",
                _ => "trust-2",
            })
            .expect("a row")
        })
        .collect();
    assert!(rows[0].top() < rows[1].top() && rows[1].top() < rows[2].top());
    for s in &spoken {
        for k in &keys {
            assert!(!s.contains(k.as_str()), "a key in the tree: {s:?}");
        }
    }

    let vcx = host(
        cx,
        UserSection::SafetyNumbers,
        state_with(vec![contact(4, "Ada")]),
    );
    assert!(says(&tree_now(vcx), t("settingsRedesign.safety.count.one")));
}

/// The visible label is "Compare"; the accessible name keeps the long form. Tab reaches it and Enter opens the same
/// comparison dialog.
#[gpui::test]
fn compare_button_keeps_long_accessible_name_and_opens_dialog_by_keyboard(cx: &mut TestAppContext) {
    let vcx = host(
        cx,
        UserSection::SafetyNumbers,
        state_with(vec![contact(1, "Ada")]),
    );
    let w = vcx.update(|window, _| window.window_handle().window_id());
    let long = tf("privacy.compare", &[("name", "Ada")]);
    assert_eq!(long, "Compare safety numbers with Ada");
    let tree = tree_now(vcx);
    assert!(tree.find("Button", &long).is_some(), "the long name");
    assert!(
        tree.find("Button", t("settingsRedesign.safety.compare"))
            .is_none(),
        "never the bare word as the name"
    );
    let mut reached = false;
    for _ in 0..6 {
        if tab(vcx) == long {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches Compare");
    assert!(!vcx.update(|_, cx| compare::model_in(w, cx).open));
    press(vcx, "enter");
    assert!(
        vcx.update(|_, cx| compare::model_in(w, cx).open),
        "Enter opened the comparison"
    );
}

/// W-11: after the comparison is approved, the dialog closes and focus lands on the section's heading: a Heading node
/// named "Safety numbers", at level 1.
#[gpui::test]
fn an_approval_puts_focus_on_the_safety_numbers_heading(cx: &mut TestAppContext) {
    let vcx = host(
        cx,
        UserSection::SafetyNumbers,
        state_with(vec![contact(1, "Ada")]),
    );
    let w = vcx.update(|window, _| window.window_handle().window_id());
    let mut reached = false;
    for _ in 0..6 {
        if tab(vcx) == tf("privacy.compare", &[("name", "Ada")]) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches Compare");
    press(vcx, "enter");
    assert!(vcx.update(|_, cx| compare::model_in(w, cx).open));
    // The core's answer was Ok: what `approve` runs then.
    vcx.update(compare::approved);
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| compare::model_in(w, cx).open), "closed");
    assert_eq!(
        focused(vcx),
        Some((
            "Heading".to_owned(),
            t("settingsRedesign.nav.safetyNumbers").to_owned()
        )),
        "focus is on the section's heading"
    );
    let level = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        let focus = update.focus;
        update
            .nodes
            .iter()
            .find(|(id, _)| *id == focus)
            .and_then(|(_, n)| n.level())
    });
    assert_eq!(level, Some(1), "level 1");
}

/// Nobody to compare with: the empty card's two lines, and the count stays.
#[gpui::test]
fn safety_numbers_empty_state(cx: &mut TestAppContext) {
    let vcx = host(cx, UserSection::SafetyNumbers, state_with(Vec::new()));
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.safety.empty")));
    assert!(says(&tree, t("settingsRedesign.safety.emptyHint")));
    assert!(says(
        &tree,
        &tf("settingsRedesign.safety.count.other", &[("n", "0")])
    ));
    assert!(vcx.debug_bounds("trust-0").is_none());
}

/// Both sections keep `Tree::lint` clean, and Tab walks their controls in visual order.
#[gpui::test]
fn privacy_a11y_lint_clean(cx: &mut TestAppContext) {
    let switch = Rc::new(Switch(Cell::new(false)));
    set_test_source(Some(Rc::new(Src(switch))));
    let vcx = host(cx, UserSection::Privacy, with_blocked(true));
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "Privacy");
    let walk: Vec<String> = (0..3).map(|_| tab(vcx)).collect();
    assert_eq!(
        walk,
        [
            t("previews.setting"),
            t("block.unblock"),
            t("block.unblock"),
        ],
        "Link previews, then Unblock on Ada and on Mira"
    );
    set_test_source(None);

    let mut verified = contact(2, "Björn");
    verified.verified = true;
    let mut unshared = contact(3, "Ed");
    unshared.shared = false;
    let vcx = host(
        cx,
        UserSection::SafetyNumbers,
        state_with(vec![contact(1, "Ada"), verified, unshared]),
    );
    let tree = tree_now(vcx);
    assert_eq!(tree.lint(), Vec::new(), "Safety numbers");
    let walk: Vec<String> = (0..2).map(|_| tab(vcx)).collect();
    assert_eq!(
        walk,
        [
            tf("privacy.compare", &[("name", "Ada")]),
            tf("privacy.compare", &[("name", "Björn")]),
        ],
        "Compare on each row with a key; Ed's row has the note instead"
    );
}
