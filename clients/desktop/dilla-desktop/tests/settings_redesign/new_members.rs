//! Task 16: New members in one draft (README §4 to §7). The section reads on open (no "Load welcome settings" step);
//! Welcome message (Welcome channel, "A Bot channel"; Message, a textarea with its placeholders) and Join role (its note,
//! "Role given to new members") save together from the draft bar, whose Saving, Saved and failed states stand for the
//! old status lines. Without Manage roles the join role stays, off, with its reason; with the Bot not ready a warn
//! banner offers "Open Bot" (through the guard) and the controls are off.

use std::rc::Rc;

use dilla_client::state::roles::RoleSummary;
use dilla_client::state::server_admin::WelcomeSettings;
use dilla_client::state::{AppState, ChannelId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::server_settings::ServerSettingsView;
use dilla_desktop::screens::server_settings::seam::{AdminCall, TestAdmin};
use dilla_desktop::screens::server_settings::welcome::WelcomeDraft;
use dilla_desktop::strings::t;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::frame_app::{focused, lone_server_view, press, redraw};
use crate::support::{COMMUNITY, click_node, managed_state, says, tree_now};

// ---- helpers ----

const GENERAL: ChannelId = ChannelId([7; 16]);
const WELCOME: ChannelId = ChannelId([8; 16]);
const CREW: [u8; 16] = [21; 16];
const ARTIST: [u8; 16] = [22; 16];

fn role(id: [u8; 16], name: &str, position: u32) -> RoleSummary {
    RoleSummary {
        id,
        name: name.into(),
        color: 0,
        position,
        hoist: false,
        mentionable: false,
        allow: 0,
        deny: 0,
        members: 0,
    }
}

/// Midgard with a ready Bot (welcome and roles capabilities), two Bot channels (#general, #welcome) and two roles.
fn midgard() -> AppState {
    let mut s = managed_state(COMMUNITY);
    let mut welcome = s.channels[0].clone();
    welcome.id = WELCOME;
    welcome.name = "welcome".into();
    welcome.position = 1;
    s.channels.push(welcome);
    if let Some(c) = s.bot_admin.catalog.get_mut(&COMMUNITY) {
        c.bot_channels = Some(vec![GENERAL, WELCOME]);
    }
    if let Some(i) = s.bot_admin.installation.get_mut(&COMMUNITY) {
        i.capabilities |= 1 << 2;
    }
    s.roles.roles.insert(
        COMMUNITY,
        vec![
            role([0; 16], "@everyone", 0),
            role(CREW, "crew", 2),
            role(ARTIST, "artist", 1),
        ],
    );
    s
}

/// New members over `state`, the Bot's answers given by a test admin that holds `welcome` and `join` as saved. The
/// drafts start unread, so what is drawn is what the open read.
fn open(
    cx: &mut TestAppContext,
    state: AppState,
    welcome: Option<WelcomeSettings>,
    join: Option<[u8; 16]>,
) -> (
    Entity<ServerSettingsView>,
    &mut VisualTestContext,
    Rc<TestAdmin>,
) {
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(ServerSection::NewMembers), state);
    let test = Rc::new(TestAdmin::default());
    *test.welcome.borrow_mut() = welcome;
    test.join_role.set(join);
    let body = view.read_with(vcx, |v, _| v.body());
    {
        let test = test.clone();
        body.update(vcx, move |b, cx| {
            b.set_test_admin(test);
            *b.welcome.borrow_mut() = WelcomeDraft::default();
            *b.join_role.borrow_mut() = Default::default();
            cx.notify();
        });
    }
    redraw(vcx);
    redraw(vcx);
    (view, vcx, test)
}

fn saved(channel: ChannelId, template: &str) -> WelcomeSettings {
    WelcomeSettings {
        channel,
        template: template.into(),
        server_name: "Midgard".into(),
    }
}

/// The value of the select named `name` (its accessible value).
fn select_value(vcx: &mut VisualTestContext, name: &str) -> Option<String> {
    tree_now(vcx)
        .find("ComboBox", name)
        .and_then(|n| n.value.clone())
}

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

// ---- tests ----

/// The section reads on open: no Load step, the form at once.
#[gpui::test]
fn new_members_loads_on_open_without_a_load_step(cx: &mut TestAppContext) {
    let (_view, vcx, test) = open(cx, midgard(), None, None);
    let tree = tree_now(vcx);
    assert!(!tree.has("Button", t("admin.bot.welcomeSettings.load")));
    assert!(says(&tree, "What Glenn does when someone joins."));
    assert!(says(&tree, t("settingsRedesign.newMembers.group.welcome")));
    assert!(says(&tree, t("settingsRedesign.newMembers.group.join")));
    assert!(tree.has("ComboBox", t("settingsRedesign.newMembers.channel")));
    assert!(
        tree.has("TextInput", t("settingsRedesign.newMembers.message"))
            || tree.has(
                "MultilineTextInput",
                t("settingsRedesign.newMembers.message")
            )
    );
    assert!(tree.has("ComboBox", t("settingsRedesign.newMembers.joinRole")));
    assert!(described(vcx, t("settingsRedesign.selfRoles.channelHint")));
    assert!(described(
        vcx,
        t("settingsRedesign.newMembers.joinRoleHint")
    ));
    assert!(says(
        &tree_now(vcx),
        t("settingsRedesign.newMembers.joinNote")
    ));
    let calls = test.calls.borrow().clone();
    assert!(calls.contains(&AdminCall::ReadWelcome), "{calls:?}");
    assert!(calls.contains(&AdminCall::ReadJoinRole), "{calls:?}");
    // No old status lines.
    assert!(!says(
        &tree_now(vcx),
        t("admin.bot.welcomeSettings.waiting")
    ));
}

/// One Save sends the channel, the message and the join role; Reset puts all three back.
#[gpui::test]
fn channel_message_and_role_save_together(cx: &mut TestAppContext) {
    let (view, vcx, test) = open(cx, midgard(), Some(saved(GENERAL, "Hi {member}")), None);
    let ws = view.read_with(vcx, |v, _| v.workspace());
    let body = view.read_with(vcx, |v, _| v.body());
    let (welcome, join) = body.read_with(vcx, |b, _| (b.welcome.clone(), b.join_role.clone()));
    let change = |vcx: &mut VisualTestContext| {
        welcome.borrow_mut().channel = Some(WELCOME);
        welcome.borrow_mut().template = "Welcome, {member}!".into();
        join.borrow_mut().value = Some(CREW);
        body.update(vcx, |_, cx| cx.notify());
        redraw(vcx);
    };
    change(vcx);
    assert!(ws.borrow().flags().is_some_and(|f| f.dirty && f.can_save));
    test.calls.borrow_mut().clear();
    click_node(vcx, "Button", "Reset");
    redraw(vcx);
    assert_eq!(welcome.borrow().channel, Some(GENERAL));
    assert_eq!(welcome.borrow().template, "Hi {member}");
    assert_eq!(join.borrow().value, None);
    assert!(ws.borrow().flags().is_none_or(|f| !f.dirty));
    assert!(test.calls.borrow().is_empty(), "Reset sends nothing");

    change(vcx);
    click_node(vcx, "Button", "Save");
    redraw(vcx);
    redraw(vcx);
    let calls = test.calls.borrow().clone();
    assert_eq!(
        calls,
        vec![
            AdminCall::SetJoinRole(Some(CREW)),
            AdminCall::SaveWelcome(saved(WELCOME, "Welcome, {member}!")),
        ]
    );
    assert!(ws.borrow().flags().is_some_and(|f| !f.dirty && !f.busy));
    assert!(ws.borrow().saved_at().is_some(), "the draft bar says Saved");

    // A refused save: the draft bar's failed state, not a status line.
    test.fail.set(true);
    welcome.borrow_mut().template = "Hello again".into();
    body.update(vcx, |_, cx| cx.notify());
    redraw(vcx);
    click_node(vcx, "Button", "Save");
    redraw(vcx);
    redraw(vcx);
    assert!(
        ws.borrow().footer().is_some_and(|f| f.failed),
        "the draft bar says it could not be saved"
    );
}

/// Manage server without Manage roles: the join role control stays, off, with the reason.
#[gpui::test]
fn join_role_reason_without_manage_roles(cx: &mut TestAppContext) {
    let mut state = midgard();
    state.roles.access.insert(
        COMMUNITY,
        dilla_client::features::roles::rank::access_of(
            u64::from(dilla_client::features::roles::perm::MANAGE_COMMUNITY),
            1,
            false,
        ),
    );
    let (_view, vcx, test) = open(cx, state, None, Some(CREW));
    let tree = tree_now(vcx);
    let select = tree
        .find("ComboBox", t("settingsRedesign.newMembers.joinRole"))
        .expect("the join role control stays");
    assert!(select.disabled, "and is off");
    assert!(described(
        vcx,
        t("settingsRedesign.newMembers.needsManageRoles")
    ));
    assert!(
        !test.calls.borrow().contains(&AdminCall::ReadJoinRole),
        "nothing is read without the permissions"
    );
}

/// The Bot not ready: a warn banner with "Open Bot", which goes through the guard; the controls are off.
#[gpui::test]
fn bot_not_ready_banner_open_bot_goes_through_guard(cx: &mut TestAppContext) {
    let mut state = midgard();
    if let Some(i) = state.bot_admin.installation.get_mut(&COMMUNITY) {
        i.state = 1;
    }
    let (view, vcx, _test) = open(cx, state, None, None);
    let tree = tree_now(vcx);
    assert!(says(
        &tree,
        "Glenn is not ready, so these can’t be changed yet."
    ));
    assert!(
        vcx.debug_bounds("settings-banner-new-members-bot")
            .is_some()
    );
    for name in [
        t("settingsRedesign.newMembers.channel"),
        t("settingsRedesign.newMembers.joinRole"),
    ] {
        assert!(
            tree.find("ComboBox", name).is_some_and(|n| n.disabled),
            "{name} is off"
        );
    }
    click_node(vcx, "Button", t("settingsRedesign.bot.openBot"));
    redraw(vcx);
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Bot)
    );
}

/// An existing welcome channel, message and join role show as they are, untouched (no draft).
#[gpui::test]
fn welcome_and_join_values_survive(cx: &mut TestAppContext) {
    let (view, vcx, _test) = open(
        cx,
        midgard(),
        Some(saved(WELCOME, "Hej {member}, välkommen till {server}!")),
        Some(ARTIST),
    );
    assert_eq!(
        select_value(vcx, t("settingsRedesign.newMembers.channel")).as_deref(),
        Some("welcome")
    );
    assert_eq!(
        select_value(vcx, t("settingsRedesign.newMembers.joinRole")).as_deref(),
        Some("artist")
    );
    let body = view.read_with(vcx, |v, _| v.body());
    let field = body.read_with(vcx, |b, cx| b.welcome_template.read(cx).value().to_string());
    assert_eq!(field, "Hej {member}, välkommen till {server}!");
    let ws = view.read_with(vcx, |v, _| v.workspace());
    assert!(
        ws.borrow()
            .flags()
            .is_none_or(|f| !f.dirty && !f.offer_save)
    );
}

/// `Tree::lint` clean; Tab walks the channel, the message, the placeholders and the join role in visual order.
#[gpui::test]
fn new_members_a11y_lint_clean(cx: &mut TestAppContext) {
    let (_view, vcx, _test) = open(cx, midgard(), Some(saved(GENERAL, "Hi")), None);
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let mut walk: Vec<String> = Vec::new();
    for _ in 0..40 {
        press(vcx, "tab");
        if let Some((_, n)) = focused(vcx) {
            if walk.contains(&n) {
                break;
            }
            walk.push(n);
        }
    }
    let at = |name: &str| walk.iter().position(|n| n == name);
    let channel = at(t("settingsRedesign.newMembers.channel")).expect("the channel");
    let member = at("{member}").expect("the {member} placeholder");
    let join = at(t("settingsRedesign.newMembers.joinRole")).expect("the join role");
    assert!(channel < member && member < join, "{walk:?}");
}
