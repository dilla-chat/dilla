//! Task 15: Channels and Emoji & GIFs on the redesign's rows (README §4 to §7). Channels: one group per category with
//! its buttons in the heading line, Tight rows, row buttons with full names ("Move general up"), moves at once, and the
//! Edit dialog saving everything (Bot channel and Advanced permissions included) only on its Save; the Releases channel
//! left for Bot. Emoji & GIFs: the count and Add emoji in the Custom emoji heading, "Remove :{name}:?", the GIFs note,
//! the Giphy key (Remove confirms) and Rating (at once, with the row's Saved).

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::features::channel_access::{ChannelDraft, ChipTarget};
use dilla_client::features::channel_save::{ChannelSaved, Part};
use dilla_client::features::server_admin::{AdminError, Direction, Tri, perm};
use dilla_client::state::server_admin::{GifRating, GifSettings};
use dilla_client::state::{AppState, ChannelId, CommunityId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::server_settings::seam::{AdminCall, TestAdmin};
use dilla_desktop::screens::server_settings::{Body, ServerSettingsView};
use dilla_desktop::screens::settings_host::Dest;
use dilla_desktop::screens::settings_status;
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::settings::row::RowStatus;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::frame_app::{focused, press, redraw};
use crate::support::{centre_of, click_node, says, tree_now};

// ---- helpers ----

pub(crate) fn fixture(name: &str) -> AppState {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../parity/fixtures/server-settings/{name}.json"));
    dilla_desktop::fixture::Fixture::load(&path, None)
        .expect("the fixture")
        .state
}

pub(crate) fn channel(state: &AppState, name: &str) -> ChannelId {
    let community = state.communities[0].id;
    state.channel_named(community, name).expect(name).id
}

/// The server settings of fixture `name` on `section`, their server admin calls recorded instead of sent.
pub(crate) fn open<'a>(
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

pub(crate) fn body_of(
    view: &Entity<ServerSettingsView>,
    vcx: &mut VisualTestContext,
) -> Entity<Body> {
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
pub(crate) fn click_in_dialog(vcx: &mut VisualTestContext, role: &str, name: &str) {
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
pub(crate) fn described(vcx: &mut VisualTestContext, text: &str) -> bool {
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
        vec![AdminCall::SaveChannel(
            general,
            ChannelDraft {
                bot: Some(true),
                ..ChannelDraft::default()
            }
        )]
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
        &calls[0],
        AdminCall::SaveChannel(channel, draft)
            if *channel == dev && draft.access.is_none() && sent_deny(draft, everyone)
    ));
}

/// Review C1: the access picker and Advanced permissions on one Save both land. The grid's entries go first and the
/// access save (which reads the rows again and changes VIEW_CHANNEL alone) after them, so making the channel private
/// and denying Send for @everyone both stay.
#[gpui::test]
fn picker_private_and_grid_edit_both_land(cx: &mut TestAppContext) {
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
            b.access_remove(
                dev,
                dilla_desktop::screens::access_chips::EVERYONE_KEY,
                window,
                cx,
            );
            b.confirm_private(window, cx);
            b.perm_set(
                dev,
                (0, everyone),
                perm::SEND_MESSAGES,
                Tri::Deny,
                window,
                cx,
            );
        })
    });
    redraw(vcx);
    assert!(
        body.read_with(vcx, |b, _| b.access_draft())
            .is_some_and(|d| d.private)
    );
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    let calls = test.calls.borrow().clone();
    assert_eq!(calls.len(), 1, "one Save of both: {calls:?}");
    assert!(
        matches!(
            &calls[0],
            AdminCall::SaveChannel(channel, draft)
                if *channel == dev
                    && draft.access.as_ref().is_some_and(|a| a.private)
                    && sent_deny(draft, everyone)
        ),
        "{calls:?}"
    );
}

/// Whether `draft` gives the role `target` a Send deny.
fn sent_deny(draft: &ChannelDraft, target: [u8; 16]) -> bool {
    draft
        .entries
        .iter()
        .any(|(entry, (_, deny))| *entry == (0, target) && deny & perm::SEND_MESSAGES != 0)
}

/// Review ruling: the access picker owns View channel, and the grid has no View channel row to disagree with it
/// (`channel_grid_bits` leaves viewing out), with or without an access draft.
#[gpui::test]
fn the_grid_has_no_view_channel_row(cx: &mut TestAppContext) {
    let (view, vcx, _test, state) =
        open(cx, "channel-permissions", ServerSection::Channels, |_| {});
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
            );
        })
    });
    // Tall enough for the dialog's Advanced permissions and the grid under them.
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2400.0)));
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("chperm.advanced"));
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("chperm.everyone"));
    redraw(vcx);
    // The grid is open, without viewing among its bits, and the access draft changes none of its rows.
    assert!(!dilla_client::features::server_admin::channel_grid_bits(
        perm::VIEW_CHANNEL
    ));
    let rows = |vcx: &mut VisualTestContext| {
        tree_now(vcx)
            .nodes
            .iter()
            .filter(|n| n.role == "RadioGroup")
            .count()
    };
    let before = rows(vcx);
    assert!(before > 0, "the grid is open");
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.access_remove(
                dev,
                dilla_desktop::screens::access_chips::EVERYONE_KEY,
                window,
                cx,
            );
            b.confirm_private(window, cx);
        })
    });
    redraw(vcx);
    assert!(body.read_with(vcx, |b, _| b.access_draft()).is_some());
    assert_eq!(rows(vcx), before, "no row appears or goes with the draft");
}

/// Review round 2: a Save refused part-way keeps what did not land, and the next Save sends it: the same permissions, of
/// which the client writes the rest, without the Bot channel mark, which landed.
#[gpui::test]
fn a_save_refused_part_way_retries_only_the_rest(cx: &mut TestAppContext) {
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
    // A second entry (any role id: the grid writes by target).
    let other = [0x55; 16];
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.perm_set(
                dev,
                (0, everyone),
                perm::SEND_MESSAGES,
                Tri::Deny,
                window,
                cx,
            );
            b.perm_set(dev, (0, other), perm::SEND_MESSAGES, Tri::Allow, window, cx);
            b.access_remove(
                dev,
                dilla_desktop::screens::access_chips::EVERYONE_KEY,
                window,
                cx,
            );
            b.confirm_private(window, cx);
            b.set_bot_channel(dev, true, cx);
        })
    });
    redraw(vcx);
    test.calls.borrow_mut().clear();
    // @everyone landed, the other did not: the client answers so (`ChannelSaved`), and its next Save writes the rest.
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        saved: vec![Part::Access(ChipTarget::Everyone), Part::Bot],
        left: vec![Part::Access(ChipTarget::Role(other))],
        stopped: Some((
            Part::Access(ChipTarget::Role(other)),
            refusal(403, "E_FORBIDDEN"),
        )),
        ..ChannelSaved::default()
    });
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
    let calls = test.calls.borrow().clone();
    let [
        AdminCall::SaveChannel(_, first),
        AdminCall::SaveChannel(_, second),
    ] = calls.as_slice()
    else {
        panic!("one call a Save: {calls:?}");
    };
    assert_eq!((first.bot, second.bot), (Some(true), None));
    let permissions = |d: &ChannelDraft| (d.access.clone(), d.entries.clone());
    assert_eq!(permissions(first), permissions(second));
}

pub(crate) fn refusal(status: u16, code: &str) -> AdminError {
    AdminError {
        status,
        code: code.into(),
    }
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
    // Review M5: each Remove is named for its emoji ("Remove :party:").
    let named: Vec<String> = tree_now(vcx)
        .nodes
        .iter()
        .filter(|n| n.role == "Button")
        .filter_map(|n| n.name().map(str::to_owned))
        .filter(|l| l.starts_with("Remove :") && l.ends_with(':'))
        .collect();
    assert!(!named.is_empty(), "each Remove names its emoji");
    let first = named[0].clone();
    let emoji = first.trim_start_matches("Remove ").to_owned();
    assert_eq!(
        first,
        tf(
            "settingsRedesign.emojiGifs.removeNamed",
            &[("name", emoji.trim_matches(':'))]
        )
    );
    click_node(vcx, "Button", &first);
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

/// Review M6: GIF settings not read yet: the GIFs group with a skeleton, no rows.
#[gpui::test]
fn gifs_unread_show_a_skeleton(cx: &mut TestAppContext) {
    let (_view, vcx, _test, _state) = open(cx, "gifs", ServerSection::Emoji, |s| {
        s.server_admin.gifs.clear();
    });
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.emojiGifs.group.gifs")));
    assert!(
        described(vcx, t("settingsRedesign.state.loading.gifs")),
        "the skeleton says what loads"
    );
    assert!(!tree.has("Button", t("settingsRedesign.emojiGifs.replace")));
}

/// GIF settings that could not be read say so instead of loading for ever; Try again reads them again.
#[gpui::test]
fn gif_settings_that_cannot_be_read_say_so(cx: &mut TestAppContext) {
    let (view, vcx, test, state) = open(cx, "gifs", ServerSection::Emoji, |s| {
        s.server_admin.gifs.clear();
    });
    let failed = t("settingsRedesign.state.couldNotLoad.gifs");
    let loading = t("settingsRedesign.state.loading.gifs");
    let body = body_of(&view, vcx);
    test.fail.set(true);
    vcx.update(|window, cx| body.update(cx, |b, cx| b.load_for(ServerSection::Emoji, window, cx)));
    redraw(vcx);
    assert!(says(&tree_now(vcx), failed));
    assert!(!described(vcx, loading), "no skeleton beside it");
    test.fail.set(false);
    click_node(vcx, "Button", t("settingsRedesign.state.retry"));
    redraw(vcx);
    assert_eq!(
        *test.calls.borrow(),
        vec![AdminCall::ReadGifs, AdminCall::ReadGifs]
    );
    assert!(!says(&tree_now(vcx), failed));
    let mut read = (*state).clone();
    with_key(&mut read);
    view.update(vcx, |v, cx| v.set_state(Arc::new(read), cx));
    redraw(vcx);
    let replace = t("settingsRedesign.emojiGifs.replace");
    assert!(tree_now(vcx).has("Button", replace));
    // A later read that fails takes nothing away.
    test.fail.set(true);
    vcx.update(|window, cx| body.update(cx, |b, cx| b.load_for(ServerSection::Emoji, window, cx)));
    redraw(vcx);
    assert!(tree_now(vcx).has("Button", replace));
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

// ---- the Releases channel row, for the Bot page ----

/// A window holding the server settings and, beside them, what `server_settings::releases_row` draws from a child
/// entity's render (as the Bot page will).
struct ReleasesHost {
    settings: Entity<ServerSettingsView>,
    community: CommunityId,
}

impl gpui::Render for ReleasesHost {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement as _, Styled as _};
        let row = dilla_desktop::screens::server_settings::releases_row(self.community, window, cx);
        gpui::div()
            .size_full()
            .flex()
            .child(
                gpui::div()
                    .w(gpui::px(900.0))
                    .h_full()
                    .child(self.settings.clone()),
            )
            .child(gpui::div().flex_1().children(row))
    }
}

fn releases<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
) -> (Entity<ServerSettingsView>, &'a mut VisualTestContext) {
    use gpui::AppContext as _;
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let state = fixture(name);
    let community = state.communities[0].id;
    let (host, vcx) = cx.add_window_view(|window, cx| {
        let settings = cx.new(|cx| {
            ServerSettingsView::new(
                community,
                Arc::new(state),
                None,
                dilla_desktop::screens::shell::Clock::Fixed {
                    now: 1_800_000_000,
                    utc: true,
                },
                Some(ServerSection::Overview),
                window,
                cx,
            )
        });
        ReleasesHost {
            settings,
            community,
        }
    });
    vcx.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(900.0)));
    redraw(vcx);
    redraw(vcx);
    let settings = host.read_with(vcx, |h, _| h.settings.clone());
    (settings, vcx)
}

/// `releases_row` draws the switch with its reason (held: its description), asks before turning off (Cancel keeps it
/// on, nothing sent) and says a refused turn-on in an alert.
#[gpui::test]
fn releases_row_draws_the_switch_its_confirm_and_its_refusal(cx: &mut TestAppContext) {
    let (_settings, vcx) = releases(cx, "releases-unavailable");
    let switch = tree_now(vcx)
        .find("Switch", t("admin.releases.label"))
        .cloned()
        .expect("the switch");
    assert!(switch.disabled, "held");
    assert!(
        described(vcx, t("admin.releases.noBot")),
        "the held switch says why"
    );

    let (settings, vcx) = releases(cx, "releases");
    let on = |vcx: &mut VisualTestContext| {
        let _ = tree_now(vcx);
        vcx.update(|window, _| {
            window
                .a11y_tree_update()
                .expect("accessibility is on")
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.label() == Some(t("admin.releases.label")) && n.toggled().is_some()
                })
                .and_then(|(_, n)| n.toggled())
                .map(|v| format!("{v:?}"))
        })
    };
    assert_eq!(on(vcx).as_deref(), Some("True"));
    click_node(vcx, "Switch", t("admin.releases.label"));
    redraw(vcx);
    assert!(
        says(&tree_now(vcx), t("admin.releases.off.title")),
        "turning off asks first"
    );
    click_in_dialog(vcx, "Button", t("admin.cancel"));
    redraw(vcx);
    assert!(!says(&tree_now(vcx), t("admin.releases.off.title")));
    assert_eq!(on(vcx).as_deref(), Some("True"), "Cancel keeps it on");

    let body = body_of(&settings, vcx);
    body.update(vcx, |b, cx| b.fail_releases("E_FORBIDDEN", cx));
    redraw(vcx);
    let said = dilla_desktop::strings::tf("admin.releases.error.other", &[("code", "E_FORBIDDEN")]);
    assert!(
        tree_now(vcx)
            .nodes
            .iter()
            .any(|n| n.role == "Alert" && n.name() == Some(said.as_str())),
        "the refusal is an alert"
    );
}

fn read_out(vcx: &mut VisualTestContext, words: &str) -> bool {
    let tree = tree_now(vcx);
    let mut alerts = tree.nodes.iter().filter(|n| n.role == "Alert");
    alerts.any(|n| n.name() == Some(words))
}

/// A refusal on the page is read out as it arrives.
#[gpui::test]
fn a_refused_move_is_read_out(cx: &mut TestAppContext) {
    let (_view, vcx, test, _state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |_| {});
    test.fail.set(true);
    let up = tf(
        "settingsRedesign.channels.upNamed",
        &[("name", "Daily standup")],
    );
    click_node(vcx, "Button", &up);
    redraw(vcx);
    let refused = tf(
        "admin.channels.error.move",
        &[("name", "Daily standup"), ("code", "E_NETWORK")],
    );
    assert!(read_out(vcx, &refused));
}

/// And so is one in a dialog.
#[gpui::test]
fn a_category_without_a_name_is_read_out(cx: &mut TestAppContext) {
    let (_view, vcx, _test, _state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |_| {});
    click_node(vcx, "Button", t("admin.channels.newCategory"));
    redraw(vcx);
    click_in_dialog(vcx, "Button", t("admin.category.submit"));
    redraw(vcx);
    assert!(read_out(vcx, t("admin.category.error.empty")));
}
