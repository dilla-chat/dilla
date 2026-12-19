//! Task 20: Bot and Music (README §4). The Bot page's groups: `{bot}` (the status card, the health row second),
//! Capabilities (a section draft whose Save asks for a second factor, then sends the set), Voice, Channels (with the
//! Releases row that left Channels) and Webhooks. Disable confirms in the danger tone, then sends (the instance's disable
//! takes no second factor); the card's actions say how they went beside its presence line, and are announced. Music:
//! Who can DJ (role chips, edited in Roles), Playback and Sources, its rows one section draft, held until the Bot is
//! ready.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_client::state::server_admin::{ReleasesAvailability, ReleasesSettings};
use dilla_client::state::{AppState, UserId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::bot_admin::bot_page::{self, StepUp};
use dilla_desktop::screens::settings_host::Dest;
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::{t, tf};
use gpui::{TestAppContext, VisualTestContext};
use zeroize::Zeroizing;

use crate::frame_app::{focused, lone_server_view, press, redraw};
use crate::support::{COMMUNITY, click_node, managed_state, says, tree_now};

/// The Bot's installation in `s`.
fn installation(s: &mut AppState) -> &mut dilla_client::state::bot_admin::Installation {
    s.bot_admin
        .installation
        .get_mut(&COMMUNITY)
        .expect("an installation")
}

/// The window's latest announcement: its text and whether it interrupts (assertive).
fn announced(vcx: &mut VisualTestContext) -> Option<(String, bool)> {
    vcx.update(|window, cx| {
        let text = dilla_desktop_ui::a11y::last_announcement(window, cx)?;
        let assertive = dilla_desktop_ui::a11y::last_announcement_assertive(window, cx)?;
        Some((text.to_string(), assertive))
    })
}

type View = gpui::Entity<dilla_desktop::screens::server_settings::ServerSettingsView>;

/// The Bot's name as the page shows it (no member row: the fallback).
fn bot() -> &'static str {
    t("serverSettings.bot.fallbackName")
}

fn state() -> AppState {
    let mut s = managed_state(COMMUNITY);
    let general = s.channels[0].id;
    s.server_admin.releases.insert(
        COMMUNITY,
        ReleasesSettings {
            enabled: true,
            channel: Some(general),
            availability: ReleasesAvailability::Available,
        },
    );
    s
}

/// The section open over `state`, with every Bot and Music call written to the returned log and a second factor that
/// answers at once ("step-up" in the log).
fn open(
    cx: &mut TestAppContext,
    section: ServerSection,
    state: AppState,
) -> (View, &mut VisualTestContext, Rc<RefCell<Vec<String>>>) {
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(section), state);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2400.0)));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let (log, asked) = (calls.clone(), calls.clone());
    vcx.update(|_, cx| {
        bot_page::record_calls_for_tests(log, cx);
        cx.set_global(StepUp(Rc::new(move |then, window, cx| {
            asked.borrow_mut().push("step-up".to_owned());
            then(Zeroizing::new("000000".to_owned()), window, cx);
        })));
    });
    redraw(vcx);
    (view, vcx, calls)
}

fn workspace(
    view: &View,
    vcx: &mut VisualTestContext,
) -> dilla_desktop::screens::settings_host::SettingsWorkspace {
    view.read_with(vcx, |v, _| v.workspace())
}

fn dirty(view: &View, vcx: &mut VisualTestContext) -> bool {
    workspace(view, vcx)
        .borrow()
        .flags()
        .is_some_and(|f| f.dirty)
}

/// The description (hint) of the row whose label is `label`.
fn description_of(vcx: &mut VisualTestContext, label: &str) -> Option<String> {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label) && n.description().is_some())
            .and_then(|(_, n)| n.description().map(str::to_owned))
    })
}

fn heading_y(vcx: &mut VisualTestContext, key: &str) -> f64 {
    tree_now(vcx)
        .find("Heading", t(key))
        .and_then(|n| n.bounds)
        .map(|b| b[1])
        .unwrap_or_else(|| panic!("{key}"))
}

fn tab_walk(vcx: &mut VisualTestContext) -> Vec<String> {
    let mut walk = Vec::new();
    for _ in 0..80 {
        press(vcx, "tab");
        if let Some((_, n)) = focused(vcx) {
            walk.push(n);
        }
    }
    walk
}

// ---- Bot ----

/// Review focus 1: a capability toggled is a draft (the bar shows, nothing is sent); leaving asks first; Save asks for
/// the second factor, then sends one set.
#[gpui::test]
fn bot_capabilities_draft_asks_for_step_up_on_save(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open(cx, ServerSection::Bot, state());
    assert!(says(&tree_now(vcx), t("settingsRedesign.bot.capsNote")));
    click_node(vcx, "Switch", t("serverSettings.bot.cap.polls"));
    redraw(vcx);
    assert!(dirty(&view, vcx), "a draft");
    assert!(calls.borrow().is_empty(), "nothing sent");
    let ws = workspace(&view, vcx);
    let held = ws
        .borrow_mut()
        .request(Dest::Section(SectionId::Server(ServerSection::Members)));
    assert!(
        matches!(held, dilla_desktop::edit_state::Nav::Prompt),
        "leaving asks first"
    );
    ws.borrow_mut().keep_editing();
    ws.borrow_mut().save();
    redraw(vcx);
    redraw(vcx);
    let mask = (1u64 << 1) | (1 << 8);
    assert_eq!(
        *calls.borrow(),
        vec!["step-up".to_owned(), format!("configure {mask}")],
        "the second factor, then one set"
    );
    assert!(!dirty(&view, vcx), "saved");
}

/// Disable (the card's menu) confirms in the danger tone, then disables. No second factor is asked: the instance's
/// disable takes none (coordinator ruling; server-side step-up for it is a follow-up).
#[gpui::test]
fn bot_disable_confirms_then_sends(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open(cx, ServerSection::Bot, state());
    click_node(
        vcx,
        "Button",
        &tf("serverSettings.bot.moreActions", &[("bot", bot())]),
    );
    redraw(vcx);
    click_node(
        vcx,
        "MenuItem",
        &tf("serverSettings.bot.menu.disable", &[("bot", bot())]),
    );
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        &tf("settingsRedesign.bot.disable.title", &[("bot", bot())])
    ));
    assert!(
        vcx.debug_bounds("confirm-tone-bot-disable-danger")
            .is_some(),
        "the danger tone"
    );
    assert!(calls.borrow().is_empty(), "nothing before the confirm");
    click_node(vcx, "Button", t("settingsRedesign.bot.disable.confirm"));
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["disable".to_owned()], "no step-up");
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(t("admin.bot.disabledNotice"))),
        "the card says so"
    );
    assert_eq!(
        announced(vcx),
        Some((t("admin.bot.disabledNotice").to_owned(), false))
    );
}

/// Restart says how it went in the card's hint: "restarted" once the Bot's acknowledged count caught up.
#[gpui::test]
fn bot_actions_report_in_card_hint(cx: &mut TestAppContext) {
    let mut s = state();
    installation(&mut s).restart_handled = 1;
    let (_view, vcx, calls) = open(cx, ServerSection::Bot, s);
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["restart".to_owned()]);
    let restarted = tf("serverSettings.bot.restarted", &[("bot", bot())]);
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(&restarted)),
        "the card says so"
    );
    // The card is the first group, the health row its second row.
    let tree = tree_now(vcx);
    let y = |label: &str| {
        tree.nodes
            .iter()
            .find(|n| n.name() == Some(label))
            .and_then(|n| n.bounds)
            .map(|b| b[1])
    };
    assert!(y(bot()).is_some());
    assert!(heading_y(vcx, "settingsRedesign.bot.group.caps") > y(bot()).expect("the card"));
}

/// A restart the Bot has not acknowledged yet says it is pending, beside the presence line; once the installation's
/// handled count reaches the requests the card says "restarted" (and announces it). The replies are server-shaped:
/// the requests so far and the handled count from before the request.
#[gpui::test]
fn a_restart_not_picked_up_yet_says_pending(cx: &mut TestAppContext) {
    let mut s = state();
    installation(&mut s).restart_requested = 2;
    installation(&mut s).restart_handled = 2;
    let (view, vcx, calls) = open(cx, ServerSection::Bot, s.clone());
    vcx.update(|_, cx| bot_page::answer_restart_for_tests(Ok((3, 2)), cx));
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    assert_eq!(
        *calls.borrow(),
        vec!["restart".to_owned(), "reread".to_owned()]
    );
    let pending = tf("serverSettings.bot.restartPending", &[("bot", bot())]);
    let restarted = tf("serverSettings.bot.restarted", &[("bot", bot())]);
    let hint = description_of(vcx, bot()).expect("the card's hint");
    assert!(hint.contains(&pending), "pending: {hint}");
    assert!(
        hint.contains(&tf(
            "serverSettings.bot.card",
            &[("presence", t("serverSettings.bot.online"))]
        )),
        "beside the presence line: {hint}"
    );
    assert_eq!(announced(vcx), Some((pending.clone(), false)));
    // The request reaches the installation, not yet handled: still pending.
    installation(&mut s).restart_requested = 3;
    view.update(vcx, |v, cx| v.set_state(std::sync::Arc::new(s.clone()), cx));
    redraw(vcx);
    assert!(description_of(vcx, bot()).is_some_and(|d| d.contains(&pending)));
    // The Bot picks it up.
    installation(&mut s).restart_handled = 3;
    view.update(vcx, |v, cx| v.set_state(std::sync::Arc::new(s.clone()), cx));
    redraw(vcx);
    let hint = description_of(vcx, bot()).expect("the card's hint");
    assert!(hint.contains(&restarted), "restarted: {hint}");
    assert!(!hint.contains(&pending));
    assert_eq!(announced(vcx), Some((restarted, false)));
}

fn rereads(calls: &Rc<RefCell<Vec<String>>>) -> usize {
    calls.borrow().iter().filter(|c| *c == "reread").count()
}

fn advance(vcx: &mut VisualTestContext, secs: u64) {
    for _ in 0..secs {
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
    }
}

/// A Bot that restarted (handled 2 of 2) asked once more: the reply says 3 requested, 2 handled.
fn pending_restart(
    cx: &mut TestAppContext,
) -> (
    View,
    &mut VisualTestContext,
    Rc<RefCell<Vec<String>>>,
    AppState,
) {
    let mut s = state();
    installation(&mut s).restart_requested = 2;
    installation(&mut s).restart_handled = 2;
    let (view, vcx, calls) = open(cx, ServerSection::Bot, s.clone());
    vcx.update(|_, cx| bot_page::answer_restart_for_tests(Ok((3, 2)), cx));
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    (view, vcx, calls, s)
}

/// Review of 60e8bbcec: a pending restart reads the installation again with the reply, then on a timer, until the
/// installation's handled count catches up; then it stops.
#[gpui::test]
fn a_pending_restart_rereads_until_it_lands(cx: &mut TestAppContext) {
    let (view, vcx, calls, mut s) = pending_restart(cx);
    assert_eq!(
        *calls.borrow(),
        vec!["restart".to_owned(), "reread".to_owned()],
        "read again with the reply"
    );
    advance(vcx, 2);
    assert_eq!(rereads(&calls), 2, "again 2 s later");
    advance(vcx, 2);
    assert_eq!(rereads(&calls), 3, "and 2 s after that");
    // The read lands with the Bot's acknowledgement.
    installation(&mut s).restart_requested = 3;
    installation(&mut s).restart_handled = 3;
    view.update(vcx, |v, cx| v.set_state(std::sync::Arc::new(s.clone()), cx));
    redraw(vcx);
    advance(vcx, 90);
    assert_eq!(rereads(&calls), 3, "nothing more once it landed");
    let restarted = tf("serverSettings.bot.restarted", &[("bot", bot())]);
    assert!(description_of(vcx, bot()).is_some_and(|d| d.contains(&restarted)));
}

/// A restart the Bot never picks up is read again for about a minute, then left "pending".
#[gpui::test]
fn a_pending_restart_stops_rereading_after_a_minute(cx: &mut TestAppContext) {
    let (_view, vcx, calls, _) = pending_restart(cx);
    advance(vcx, 50);
    let by_50 = rereads(&calls);
    assert!(by_50 >= 6, "still reading at 50 s: {by_50}");
    advance(vcx, 10);
    let by_60 = rereads(&calls);
    advance(vcx, 120);
    assert_eq!(rereads(&calls), by_60, "nothing after about a minute");
    assert!(by_60 <= 10, "a few reads, not a flood: {by_60}");
    let pending = tf("serverSettings.bot.restartPending", &[("bot", bot())]);
    assert!(description_of(vcx, bot()).is_some_and(|d| d.contains(&pending)));
}

/// The re-reads stop when the page closes (another section opens) or a new card action starts.
#[gpui::test]
fn a_pending_restart_stops_rereading_when_the_page_goes(cx: &mut TestAppContext) {
    let (_view, vcx, calls, _) = pending_restart(cx);
    vcx.update(|window, cx| {
        dilla_desktop::screens::server_settings::open_section(ServerSection::Music, window, cx);
    });
    redraw(vcx);
    let at_close = rereads(&calls);
    advance(vcx, 90);
    assert_eq!(rereads(&calls), at_close, "no reads for a closed page");

    let (_view, vcx, calls, _) = pending_restart(cx);
    // A new action (Disable, from the card's menu) moves on.
    click_node(
        vcx,
        "Button",
        &tf("serverSettings.bot.moreActions", &[("bot", bot())]),
    );
    redraw(vcx);
    click_node(
        vcx,
        "MenuItem",
        &tf("serverSettings.bot.menu.disable", &[("bot", bot())]),
    );
    redraw(vcx);
    click_node(vcx, "Button", t("settingsRedesign.bot.disable.confirm"));
    redraw(vcx);
    assert!(calls.borrow().iter().any(|c| c == "disable"));
    let at_refresh = rereads(&calls);
    advance(vcx, 90);
    assert_eq!(rereads(&calls), at_refresh, "a new action stops the reads");
}

/// The re-reads stop when the page's community changes.
#[gpui::test]
fn a_pending_restart_stops_rereading_when_the_community_changes(cx: &mut TestAppContext) {
    use dilla_desktop::slots::SlotCx;
    cx.update(dilla_desktop::install);
    let mut s = state();
    installation(&mut s).restart_requested = 2;
    installation(&mut s).restart_handled = 2;
    let ctx = SlotCx {
        state: std::sync::Arc::new(s),
        community: Some(COMMUNITY),
        ..SlotCx::default()
    };
    let (page, vcx) =
        cx.add_window_view(|window, cx| bot_page::BotPage::new(ctx.clone(), window, cx));
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2400.0)));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = calls.clone();
    vcx.update(|_, cx| {
        bot_page::record_calls_for_tests(log, cx);
        bot_page::answer_restart_for_tests(Ok((3, 2)), cx);
    });
    redraw(vcx);
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    assert_eq!(rereads(&calls), 1);
    let other = dilla_client::state::CommunityId([2; 16]);
    page.update(vcx, |p, _| {
        p.set_ctx(SlotCx {
            community: Some(other),
            ..ctx.clone()
        });
    });
    redraw(vcx);
    advance(vcx, 90);
    assert_eq!(rereads(&calls), 1, "no reads for another community");
}

/// A failed restart says why in the card's hint.
#[gpui::test]
fn a_failed_restart_says_why_in_the_card(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    vcx.update(|_, cx| bot_page::answer_restart_for_tests(Err("E_BUSY"), cx));
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    let why = bot_page::error_line(&dilla_client::ClientError::Sync("E_BUSY".to_owned()));
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(&why)),
        "{why}"
    );
    assert!(
        !description_of(vcx, bot())
            .is_some_and(|d| d.contains(&tf("serverSettings.bot.restarted", &[("bot", bot())]))),
    );
    assert_eq!(announced(vcx), Some((why, true)), "said at once");
}

/// A capabilities save that fails keeps the draft, and the settings footer shows the failed state with the reason
/// under the switches.
#[gpui::test]
fn a_failed_capabilities_save_shows_the_failed_bar(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open(cx, ServerSection::Bot, state());
    vcx.update(|_, cx| bot_page::fail_calls_for_tests(&[("configure", "E_CONFLICT")], cx));
    click_node(vcx, "Switch", t("serverSettings.bot.cap.polls"));
    redraw(vcx);
    workspace(&view, vcx).borrow_mut().save();
    redraw(vcx);
    redraw(vcx);
    let mask = (1u64 << 1) | (1 << 8);
    assert_eq!(
        *calls.borrow(),
        vec!["step-up".to_owned(), format!("configure {mask}")]
    );
    assert!(dirty(&view, vcx), "the draft stays");
    let footer = workspace(&view, vcx).borrow().footer().expect("the bar");
    assert!(footer.failed, "the failed bar");
    assert!(footer.save_enabled, "Save again");
    let why = bot_page::error_line(&dilla_client::ClientError::Sync("E_CONFLICT".to_owned()));
    assert!(says(&tree_now(vcx), &why), "{why}");
}

/// While the second factor is asked the draft is saving (the bar busy); a step-up the person cancels leaves the draft
/// as it was, the bar usable and nothing sent.
#[gpui::test]
fn a_cancelled_step_up_keeps_the_draft_usable(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open(cx, ServerSection::Bot, state());
    type Then = Box<dyn FnOnce(Zeroizing<String>, &mut gpui::Window, &mut gpui::App)>;
    let held: Rc<RefCell<Option<Then>>> = Rc::default();
    let (keep, asked) = (held.clone(), calls.clone());
    vcx.update(|_, cx| {
        cx.set_global(StepUp(Rc::new(move |then, _, _| {
            asked.borrow_mut().push("step-up".to_owned());
            *keep.borrow_mut() = Some(then);
        })));
    });
    click_node(vcx, "Switch", t("serverSettings.bot.cap.polls"));
    redraw(vcx);
    workspace(&view, vcx).borrow_mut().save();
    redraw(vcx);
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["step-up".to_owned()]);
    let footer = workspace(&view, vcx).borrow().footer().expect("the bar");
    assert!(footer.busy, "saving while the factor is asked");
    // Cancelled: the step-up drops its callback uncalled.
    drop(held.borrow_mut().take());
    // No redraw of the test's own: the dropped callback redraws the page.
    vcx.run_until_parked();
    let footer = workspace(&view, vcx).borrow().footer().expect("the bar");
    assert!(
        !footer.busy && !footer.failed && footer.save_enabled,
        "{footer:?}"
    );
    assert!(dirty(&view, vcx), "the draft stays");
    assert_eq!(*calls.borrow(), vec!["step-up".to_owned()], "nothing sent");
    let _ = tree_now(vcx);
    let polls = vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .find(|(_, n)| {
                n.label() == Some(t("serverSettings.bot.cap.polls")) && n.toggled().is_some()
            })
            .and_then(|(_, n)| n.toggled())
            .map(|t| format!("{t:?}"))
    });
    assert_eq!(polls.as_deref(), Some("True"), "the switch keeps the edit");
}

/// A disabled Bot: the switches are what Enable sends (the note says so); Enable asks for the second factor, sends,
/// and the card says it is enabled (announced).
#[gpui::test]
fn enable_reports_in_card_hint(cx: &mut TestAppContext) {
    let mut s = state();
    installation(&mut s).state = 4;
    let (view, vcx, calls) = open(cx, ServerSection::Bot, s);
    assert!(says(
        &tree_now(vcx),
        &tf("settingsRedesign.bot.capsOnEnable", &[("bot", bot())])
    ));
    click_node(vcx, "Switch", t("serverSettings.bot.cap.polls"));
    redraw(vcx);
    assert!(!dirty(&view, vcx), "no draft on a disabled Bot");
    click_node(vcx, "Button", t("serverSettings.bot.enable"));
    redraw(vcx);
    redraw(vcx);
    let mask = (1u64 << 1) | (1 << 8);
    assert_eq!(
        *calls.borrow(),
        vec!["step-up".to_owned(), format!("configure {mask}")]
    );
    let notice = t("admin.bot.enabledNotice");
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(notice)),
        "the card says so"
    );
    assert_eq!(announced(vcx), Some((notice.to_owned(), false)));
}

/// Rename (the card's menu) saves the name and the card says so (announced).
#[gpui::test]
fn rename_reports_in_card_hint(cx: &mut TestAppContext) {
    let glenn = UserId([12; 16]);
    let mut s = state();
    installation(&mut s).user_id = Some(glenn);
    s.members.insert(
        COMMUNITY,
        vec![dilla_client::state::Member {
            user_id: glenn,
            username: "glenn".into(),
            display: "Glenn".into(),
            kind: 1,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }],
    );
    let (_view, vcx, calls) = open(cx, ServerSection::Bot, s);
    click_node(
        vcx,
        "Button",
        &tf("serverSettings.bot.moreActions", &[("bot", "Glenn")]),
    );
    redraw(vcx);
    click_node(
        vcx,
        "MenuItem",
        &tf("serverSettings.bot.menu.rename", &[("bot", "Glenn")]),
    );
    redraw(vcx);
    click_node(vcx, "Button", t("admin.bot.name.save"));
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["rename Glenn".to_owned()]);
    let saved = t("admin.bot.name.saved");
    assert!(
        description_of(vcx, "Glenn").is_some_and(|d| d.contains(saved)),
        "the card says so"
    );
    assert_eq!(announced(vcx), Some((saved.to_owned(), false)));
}

// ---- Releases ----

/// The Releases row left Channels for the Bot page's Channels group: the switch and the channel's name show as they
/// were.
#[gpui::test]
fn releases_row_lives_in_bot_channels_and_keeps_its_value(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    let tree = tree_now(vcx);
    let switch = tree
        .find("Switch", t("admin.releases.label"))
        .expect("the releases switch");
    let name = tree
        .find("TextInput", t("admin.releases.name"))
        .expect("the name field");
    assert_eq!(name.value.as_deref(), Some("general"));
    assert!(says(&tree, t("settingsRedesign.bot.channelsNote")));
    let channels = heading_y(vcx, "settingsRedesign.bot.group.channels");
    let webhooks = heading_y(vcx, "settingsRedesign.bot.group.webhooks");
    let at = switch.bounds.expect("bounds")[1];
    assert!(channels < at && at < webhooks, "inside Channels");
}

/// Turning releases off confirms first, in the accent tone (the channel stays).
#[gpui::test]
fn releases_off_confirms_accent(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    click_node(vcx, "Switch", t("admin.releases.label"));
    redraw(vcx);
    assert!(says(&tree_now(vcx), t("admin.releases.off.title")));
    assert!(
        vcx.debug_bounds("confirm-tone-releases-off-dialog-accent")
            .is_some()
    );
}

// ---- Music ----

/// Volume and idle are one draft: two changes, one Save, one call; no "Music settings saved." line.
#[gpui::test]
fn music_rows_share_one_draft(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open(cx, ServerSection::Music, state());
    for key in [
        "settingsRedesign.music.group.dj",
        "settingsRedesign.music.group.playback",
        "settingsRedesign.music.group.sources",
    ] {
        assert!(tree_now(vcx).has("Heading", t(key)), "{key}");
    }
    click_node(vcx, "RadioButton", t("settingsRedesign.music.volume.75"));
    redraw(vcx);
    click_node(vcx, "RadioButton", t("settingsRedesign.music.idle.30"));
    redraw(vcx);
    assert!(calls.borrow().is_empty(), "nothing sent");
    assert!(dirty(&view, vcx));
    workspace(&view, vcx).borrow_mut().save();
    redraw(vcx);
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["music 75 30".to_owned()]);
    assert!(!says(&tree_now(vcx), t("serverSettings.music.saved")));
    // The idle hint names no minutes of its own.
    let hint = tf("settingsRedesign.music.idleHint", &[("bot", bot())]);
    assert!(!hint.contains("30"));
}

/// Playback waits for a ready Bot: before it is, the choices are shown but cannot change. Each choice is named by its
/// row's label.
#[gpui::test]
fn music_waits_for_a_ready_bot(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Music, state());
    let tree = tree_now(vcx);
    for label in ["serverSettings.music.volume", "serverSettings.music.idle"] {
        assert!(tree.has("RadioGroup", t(label)), "{label} names its group");
    }
    assert!(
        !tree
            .find("RadioButton", t("settingsRedesign.music.volume.75"))
            .expect("75%")
            .disabled
    );
    let mut s = state();
    installation(&mut s).state = 1;
    let (view, vcx, calls) = open(cx, ServerSection::Music, s);
    assert!(
        tree_now(vcx)
            .find("RadioButton", t("settingsRedesign.music.volume.75"))
            .expect("75%")
            .disabled,
        "held"
    );
    click_node(vcx, "RadioButton", t("settingsRedesign.music.volume.75"));
    redraw(vcx);
    assert!(!dirty(&view, vcx));
    assert!(calls.borrow().is_empty());
}

/// The roles with Control music show as chips; Edit in Roles goes through the settings guard (a draft asks first).
#[gpui::test]
fn dj_roles_show_as_chips_and_edit_in_roles_goes_through_guard(cx: &mut TestAppContext) {
    use dilla_client::state::roles::RoleSummary;
    let mut s = state();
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
                id: [31; 16],
                name: "Djs".into(),
                color: 0,
                position: 1,
                hoist: false,
                mentionable: false,
                allow: dilla_client::features::roles::perm::CONTROL_MUSIC,
                deny: 0,
                members: 0,
            },
        ],
    );
    let (view, vcx, _calls) = open(cx, ServerSection::Music, s);
    assert!(says(&tree_now(vcx), t("settingsRedesign.music.djLabel")));
    // Keyed by the role's id (two roles may share a name).
    let chip = format!("music-dj-chip-{}", "1f".repeat(16));
    assert!(vcx.debug_bounds(chip.leak()).is_some(), "Djs is a chip");
    click_node(vcx, "RadioButton", t("settingsRedesign.music.volume.75"));
    redraw(vcx);
    click_node(vcx, "Button", t("settingsRedesign.bot.editInRoles"));
    redraw(vcx);
    let ws = workspace(&view, vcx);
    assert!(ws.borrow().prompt().is_some(), "the draft asks first");
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Music)
    );
    click_node(vcx, "Button", "Discard changes");
    redraw(vcx);
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Roles)
    );
}

#[gpui::test]
fn bot_music_a11y_lint_clean(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    let at = |name: &str| {
        walk.iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("{name} in {walk:?}"))
    };
    let restart = at(t("serverSettings.bot.restart"));
    let polls = at(t("serverSettings.bot.cap.polls"));
    let roles = at(t("settingsRedesign.bot.editInRoles"));
    let releases = at(t("admin.releases.label"));
    let create = at(t("bot.webhooks.create"));
    assert!(
        restart < polls && polls < roles && roles < releases && releases < create,
        "{walk:?}"
    );
    let (_view, vcx, _calls) = open(cx, ServerSection::Music, state());
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    assert!(
        walk.iter()
            .any(|n| n == t("settingsRedesign.bot.editInRoles"))
    );
    // A segmented choice is one Tab stop, on its checked option (50%); the arrows move inside it, to 75%.
    assert!(
        walk.iter()
            .any(|n| n == t("settingsRedesign.music.volume.50"))
    );
    for v in [25, 75, 100] {
        let name = t(&format!("settingsRedesign.music.volume.{v}"));
        assert!(!walk.iter().any(|n| n == name), "{v}% is no Tab stop");
    }
    for _ in 0..80 {
        if focused(vcx).is_some_and(|(_, n)| n == t("settingsRedesign.music.volume.50")) {
            break;
        }
        press(vcx, "tab");
    }
    press(vcx, "right");
    assert_eq!(
        focused(vcx).map(|(_, n)| n),
        Some(t("settingsRedesign.music.volume.75").to_owned()),
        "the keyboard reaches 75%"
    );
}
