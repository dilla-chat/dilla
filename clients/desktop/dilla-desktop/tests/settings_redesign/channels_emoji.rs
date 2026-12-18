//! Task 15: Channels and Emoji & GIFs on the redesign's rows (README §4 to §7). Channels: one group per category with
//! its buttons in the heading line, Tight rows, row buttons with full names ("Move general up"), moves at once, and the
//! Edit dialog saving everything (Bot channel and Advanced permissions included) only on its Save; the Releases channel
//! left for Bot. Emoji & GIFs: the count and Add emoji in the Custom emoji heading, "Remove :{name}:?", the GIFs note,
//! the Giphy key (Remove confirms) and Rating (at once, with the row's Saved).

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::features::server_admin::{Direction, Tri, perm};
use dilla_client::state::server_admin::{GifRating, GifSettings};
use dilla_client::state::{AppState, ChannelId, CommunityId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::server_settings::seam::{AdminCall, TestAdmin};
use dilla_desktop::screens::server_settings::{Body, ServerSettingsView};
use dilla_desktop::screens::settings_host::Dest;
use dilla_desktop::screens::settings_status;
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::t;
use dilla_desktop_ui::components::settings::row::RowStatus;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::frame_app::{focused, press, redraw};
use crate::support::{centre_of, click_node, says, tree_now};

// ---- helpers ----

fn fixture(name: &str) -> AppState {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../parity/fixtures/server-settings/{name}.json"));
    dilla_desktop::fixture::Fixture::load(&path, None)
        .expect("the fixture")
        .state
}

fn channel(state: &AppState, name: &str) -> ChannelId {
    let community = state.communities[0].id;
    state.channel_named(community, name).expect(name).id
}

/// The server settings of fixture `name` on `section`, their server admin calls recorded instead of sent.
fn open<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    section: ServerSection,
    edit: impl FnOnce(&mut AppState),
) -> (
    Entity<ServerSettingsView>,
    &'a mut VisualTestContext,
    Rc<TestAdmin>,
    Arc<AppState>,
) {
    let mut state = fixture(name);
    edit(&mut state);
    let community: CommunityId = state.communities[0].id;
    let state = Arc::new(state);
    let (view, vcx, _) =
        crate::frame_app::lone_server_view(cx, community, Some(section), (*state).clone());
    let test = Rc::new(TestAdmin::default());
    let body = view.read_with(vcx, |v, _| v.body());
    {
        let test = test.clone();
        body.update(vcx, move |b, _| b.set_test_admin(test));
    }
    redraw(vcx);
    (view, vcx, test, state)
}

fn body_of(view: &Entity<ServerSettingsView>, vcx: &mut VisualTestContext) -> Entity<Body> {
    view.read_with(vcx, |v, _| v.body())
}

fn button_bounds(vcx: &mut VisualTestContext, name: &str) -> [f64; 4] {
    tree_now(vcx)
        .find("Button", name)
        .unwrap_or_else(|| panic!("a button named {name:?}"))
        .bounds
        .expect("bounds")
}

/// The node named `name` of `role` inside an open dialog (the dialog is drawn last).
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

fn with_key(state: &mut AppState) {
    let community = state.communities[0].id;
    state.server_admin.gifs.insert(
        community,
        GifSettings {
            on: true,
            rating: GifRating::ALL[0],
        },
    );
}

// ---- Channels ----

/// Tight rows (46 high, a hairline between) with the four buttons named in full; a category's buttons in its heading line.
#[gpui::test]
fn channels_rows_are_tight_with_named_buttons(cx: &mut TestAppContext) {
    let (_view, vcx, _test, _state) = open(cx, "channels", ServerSection::Channels, |_| {});
    let tree = tree_now(vcx);
    for name in [
        "Move ship-talk down",
        "Move general up",
        "Edit general",
        "Delete general",
        "Edit Text",
        "Move dev down",
    ] {
        assert!(tree.has("Button", name), "{name}");
    }
    assert!(
        !tree.has("Button", "edit general"),
        "the old lower-case name"
    );
    let general = button_bounds(vcx, "Edit general");
    let ship = button_bounds(vcx, "Edit ship-talk");
    assert!(
        ((general[1] - ship[1]) - 47.0).abs() < 0.6,
        "a Tight row is 46 high plus the hairline: {general:?} {ship:?}"
    );
    // The category's Edit sits on its heading's line, above its first channel.
    let text = button_bounds(vcx, "Edit Text");
    let dev = button_bounds(vcx, "Edit dev");
    assert!(text[1] < dev[1]);
    assert!(says(&tree, t("settingsRedesign.channels.intro")));
}

/// Tab reaches "Move general up" and Enter moves the channel at once.
#[gpui::test]
fn channel_buttons_reachable_by_keyboard(cx: &mut TestAppContext) {
    let (_view, vcx, test, state) = open(cx, "channels", ServerSection::Channels, |_| {});
    let mut reached = false;
    for _ in 0..80 {
        press(vcx, "tab");
        if focused(vcx).is_some_and(|(_, n)| n == "Move general up") {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches Move general up");
    press(vcx, "enter");
    redraw(vcx);
    assert_eq!(
        *test.calls.borrow(),
        vec![AdminCall::MoveChannel(
            channel(&state, "general"),
            Direction::Up
        )]
    );
}

/// README §4: inside the Edit dialog the Bot channel switch and Advanced permissions wait for its Save; Save sends them.
#[gpui::test]
fn edit_dialog_saves_bot_channel_and_permissions_only_on_save(cx: &mut TestAppContext) {
    let (view, vcx, test, state) = open(cx, "bot-channel", ServerSection::Channels, |_| {});
    let general = channel(&state, "general");
    let body = body_of(&view, vcx);
    vcx.update(|window, cx| body.update(cx, |b, cx| b.open_edit(general, window, cx)));
    redraw(vcx);
    click_node(vcx, "Switch", t("bot.channel.toggle"));
    redraw(vcx);
    assert!(test.calls.borrow().is_empty(), "the switch waits for Save");
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    assert_eq!(
        *test.calls.borrow(),
        vec![AdminCall::MarkBotChannel(general, true)]
    );

    let (view, vcx, test, state) = open(cx, "channel-permissions", ServerSection::Channels, |_| {});
    let dev = channel(&state, "dev");
    let body = body_of(&view, vcx);
    vcx.update(|window, cx| body.update(cx, |b, cx| b.open_edit(dev, window, cx)));
    let community = state.communities[0].id;
    let everyone = state
        .roles
        .access_of(community)
        .everyone_id
        .expect("@everyone");
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.perm_set(
                dev,
                (0, everyone),
                perm::SEND_MESSAGES,
                Tri::Deny,
                window,
                cx,
            )
        })
    });
    redraw(vcx);
    assert!(
        test.calls.borrow().is_empty(),
        "a permission waits for Save"
    );
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    let calls = test.calls.borrow().clone();
    assert_eq!(calls.len(), 1, "one write: {calls:?}");
    assert!(matches!(
        calls[0],
        AdminCall::SetOverwrite { channel, kind: 0, target, deny, .. }
            if channel == dev && target == everyone && deny & perm::SEND_MESSAGES != 0
    ));
}

/// The Releases channel left Channels for Bot.
#[gpui::test]
fn releases_row_is_not_in_channels(cx: &mut TestAppContext) {
    let (_view, vcx, _test, _state) = open(cx, "releases", ServerSection::Channels, |_| {});
    let tree = tree_now(vcx);
    assert!(!says(&tree, t("admin.releases.label")));
    assert!(!tree.has("Switch", t("admin.releases.label")));
}

// ---- Emoji & GIFs ----

/// The Custom emoji heading carries the count ("3 of 250") and Add emoji, on its line.
#[gpui::test]
fn emoji_heading_counts_and_add(cx: &mut TestAppContext) {
    let (_view, vcx, _test, _state) = open(cx, "emoji", ServerSection::Emoji, |_| {});
    let tree = tree_now(vcx);
    assert!(says(&tree, "3 of 250"));
    assert!(says(&tree, t("settingsRedesign.emojiGifs.group.emoji")));
    let heading = vcx
        .debug_bounds("settings-heading-emoji-custom")
        .expect("the Custom emoji heading");
    let add = button_bounds(vcx, t("emoji.add"));
    let mid = (add[1] + add[3] / 2.0) as f32;
    assert!(
        mid > f32::from(heading.top()) && mid < f32::from(heading.bottom()),
        "Add emoji is on the heading's line"
    );
}

/// The remove confirm names the emoji: "Remove :party:?".
#[gpui::test]
fn emoji_remove_title_names_the_emoji(cx: &mut TestAppContext) {
    let (_view, vcx, _test, _state) = open(cx, "emoji", ServerSection::Emoji, |_| {});
    click_node(vcx, "Button", t("settingsRedesign.emojiGifs.remove"));
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(
        tree.nodes.iter().any(|n| n
            .name()
            .is_some_and(|l| l.starts_with("Remove :") && l.ends_with(":?"))),
        "the title names the emoji"
    );
    assert!(described(
        vcx,
        t("settingsRedesign.emojiGifs.removeEmoji.body")
    ));
}

/// README §7 (O1): Remove of the Giphy key confirms; Cancel sends nothing, Remove clears it.
#[gpui::test]
fn giphy_key_remove_confirms(cx: &mut TestAppContext) {
    let (_view, vcx, test, _state) = open(cx, "gifs", ServerSection::Emoji, with_key);
    assert!(described(vcx, t("settingsRedesign.emojiGifs.keySet")));
    click_node(vcx, "Button", "Remove");
    redraw(vcx);
    assert!(says(&tree_now(vcx), "Remove the Giphy key?"));
    assert!(test.calls.borrow().is_empty());
    click_in_dialog(vcx, "Button", "Cancel");
    redraw(vcx);
    assert!(test.calls.borrow().is_empty(), "Cancel sends nothing");
    click_node(vcx, "Button", "Remove");
    click_in_dialog(vcx, "Button", "Remove");
    redraw(vcx);
    assert_eq!(*test.calls.borrow(), vec![AdminCall::ClearGifKey]);
}

/// Rating saves at once and its row says Saved.
#[gpui::test]
fn rating_saves_at_once_with_saved(cx: &mut TestAppContext) {
    let (view, vcx, test, _state) = open(cx, "gifs", ServerSection::Emoji, with_key);
    let body = body_of(&view, vcx);
    let to = GifRating::ALL[GifRating::ALL.len() - 1];
    vcx.update(|window, cx| body.update(cx, |b, cx| b.pick_rating(to, window, cx)));
    redraw(vcx);
    assert_eq!(*test.calls.borrow(), vec![AdminCall::SetGifRating(to)]);
    let status = vcx.update(|window, cx| {
        settings_status::status(
            window.window_handle().window_id(),
            (SectionId::Server(ServerSection::Emoji), "gif-rating".into()),
            cx,
        )
    });
    assert!(
        matches!(status, RowStatus::Saved { .. }),
        "the row says Saved"
    );
    let ws = view.read_with(vcx, |v, _| v.workspace());
    assert!(ws.borrow().flags().is_none_or(|f| !f.dirty));
}

/// `…/settings/gifs` (ruling R6) opens Emoji & GIFs at its GIFs group.
#[gpui::test]
fn gifs_route_lands_on_gifs_group(cx: &mut TestAppContext) {
    assert_eq!(
        ServerSection::resolve("gifs"),
        Some((ServerSection::Emoji, Some("gifs")))
    );
    let (view, vcx, _test, _state) = open(cx, "gifs", ServerSection::Overview, with_key);
    view.update(vcx, |v, cx| {
        v.request(
            Dest::Anchor(SectionId::Server(ServerSection::Emoji), "gifs"),
            cx,
        )
    });
    redraw(vcx);
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Emoji)
    );
    assert!(vcx.debug_bounds("settings-heading-emoji-gifs").is_some());
    assert!(described(vcx, t("settingsRedesign.emojiGifs.giphyKey")));
    assert!(described(vcx, t("settingsRedesign.emojiGifs.rating")));
}

// ---- accessibility ----

/// Both sections keep `Tree::lint` clean; Tab walks a category's heading buttons before its rows'.
#[gpui::test]
fn channels_emoji_a11y_lint_clean(cx: &mut TestAppContext) {
    let (_view, vcx, _test, _state) = open(cx, "channels", ServerSection::Channels, |_| {});
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Channels");
    let mut walk: Vec<String> = Vec::new();
    for _ in 0..80 {
        press(vcx, "tab");
        if let Some((_, n)) = focused(vcx) {
            if walk.contains(&n) {
                break;
            }
            walk.push(n);
        }
    }
    let at = |name: &str| walk.iter().position(|n| n == name);
    let (general, ship, text, dev) = (
        at("Edit general").expect("Edit general"),
        at("Edit ship-talk").expect("Edit ship-talk"),
        at("Edit Text").expect("Edit Text"),
        at("Edit dev").expect("Edit dev"),
    );
    assert!(ship < general && general < text && text < dev, "{walk:?}");

    let (_view, vcx, _test, _state) = open(cx, "emoji", ServerSection::Emoji, with_key);
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Emoji & GIFs");
}
