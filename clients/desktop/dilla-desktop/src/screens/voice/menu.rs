//! The stage's person menu (VoiceView.tsx `personMenu`, packages/ui PersonContextMenu, Signal §5.4): a right-click on a
//! tile, or Shift+F10 / the Menu key on the selected one, opens it at the pointer (under the tile for a key).
//!
//! What it offers, and what an item does, is [`person_menu`]'s; this file draws it ([`popup`]) wherever it opens. In its
//! head is the volume of a person who is in a call ("User volume", a shared screen's "Stream volume", 0-200 % in steps of
//! 1, which the call applies to what it plays, `session::gains`).
//!
//! Live bug T12 (Jonas, 2026-12-04): the sidebar's person rows under a voice row open the same menu
//! (VoiceChannelRow.tsx:75-105: a right-click, the Menu key or Shift+F10), with no stage open. The surface that opened it
//! draws it ([`Origin`]), so a stage and a sidebar of the same channel never draw two. A tile's Profile opens under the
//! tile, any other where the menu was.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::features::avatars::FetchPriority;
use dilla_client::features::voice_prefs::values::{Setting, VoiceValues};
use dilla_client::state::{AppState, Channel, ChannelId, CommunityId, UserId};
use gpui::{
    AnyElement, App, Bounds, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels,
    Point, Styled, Window, WindowId, anchored, deferred, div, point, px,
};

use dilla_desktop_ui::components::action_menu::ActionMenu;
use dilla_desktop_ui::components::voice_settings::Slider;
use dilla_desktop_ui::components::{Avatar, AvatarShape, AvatarSize};
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, font, text};

use super::{TileKey, client_of, name_of, ui_mut, ui_of};
use crate::screens::avatars::person_picture;
use crate::screens::person_menu::{self, PersonAt};
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// PersonContextMenu.css: 236px wide; the head 8px in (10px under), the avatar 10px from the name; the volume block 6px
/// by 8px in (8px under), its row 4px over the range.
mod m {
    pub const WIDTH: f32 = 236.0;
    pub const HEAD_PAD: f32 = 8.0;
    pub const HEAD_PAD_B: f32 = 10.0;
    pub const HEAD_GAP: f32 = 10.0;
    pub const HEAD_MB: f32 = 4.0;
    pub const VOLUME_PAD_X: f32 = 8.0;
    pub const VOLUME_PAD_T: f32 = 6.0;
    pub const VOLUME_PAD_B: f32 = 8.0;
    pub const VOLUME_GAP: f32 = 4.0;
    /// CallTile.css `.d-call-tile__chip`: 0.375rem in.
    pub const CHIP_PAD_X: f32 = 6.0;
}

/// The voice stage's layers (`deferred` priorities). GPUI prepaints and paints every deferred draw by priority alone (equal
/// priorities in tree order), so a layer under the full-screen view is hidden and takes no clicks. The full-screen tile view opens a
/// person's menu and, from it, their profile card, so both sit above the view. Settings (8), dialogs and search (10) and
/// popovers inside them (`POPOVER_PRIORITY`, 20) stay above all of these.
pub mod layer {
    /// The full-screen tile's view: over the stage and the sidebar.
    pub const FULL_SCREEN_VIEW: usize = 6;
    /// The person menu's popup (a stream's "Stream volume" slider included).
    pub const MENU: usize = 7;
    /// The profile card the menu's Profile opens. It never shows with `MENU` (the menu closes first), so their equal priority is no clash.
    pub const PROFILE_CARD: usize = 7;
}

/// contextMenuTrigger.ts: a menu opened from the keyboard sits this far in from its element's left edge.
const KEY_MENU_IN: f32 = 8.0;

pub use crate::screens::person_menu::Origin;

/// An open person menu: whose tile (the person's first device for a sidebar row), where it opened, in which channel, and
/// from which surface.
#[derive(Clone, Debug)]
pub struct OpenMenu {
    pub key: TileKey,
    pub at: Point<Pixels>,
    pub channel: ChannelId,
    pub origin: Origin,
}

/// A sidebar person row: its channel and person.
type RowKey = (ChannelId, UserId);

/// Each sidebar person row's bounds as last laid out.
pub type RowBounds = Rc<RefCell<HashMap<RowKey, Bounds<Pixels>>>>;

/// The menu's state in a window: whose tile, where it opened, and what Mute for me goes back to.
#[derive(Default)]
pub struct MenuState {
    pub open: Option<OpenMenu>,
    /// The profile card the menu's Profile opened, beside whose tile.
    pub card: Option<TileKey>,
    /// Mute for me's volume to go back to, by (stream, user).
    before_mute: HashMap<(bool, UserId), u32>,
    /// The focus of the volume in the menu's head.
    volume: Option<FocusHandle>,
    /// Each tile's bounds as last laid out: a key opens the menu under its tile.
    pub bounds: Rc<RefCell<HashMap<TileKey, Bounds<Pixels>>>>,
    /// The sidebar's person rows' focus (keyboard stops outside the Tab order): a closed menu gives the focus back there.
    rows: HashMap<RowKey, FocusHandle>,
    /// Each sidebar person row's bounds as last laid out: a key opens the menu under its row.
    pub row_bounds: RowBounds,
}

/// Opens the person menu of `key` in `channel` at `at` (a right-click's position), drawn by the `origin` surface.
pub fn open(
    w: WindowId,
    key: TileKey,
    at: Point<Pixels>,
    (channel, origin): (ChannelId, Origin),
    cx: &mut App,
) {
    if ui_of(w, cx).is_some() {
        ui_mut(w, cx).menu.open = Some(OpenMenu {
            key,
            at,
            channel,
            origin,
        });
    }
}

/// Where a menu opened from the keyboard sits: 8px in from its element's bottom left, as the web places it for a key
/// (contextMenuTrigger.ts `box.left + 8, box.bottom`).
fn under(bounds: Option<Bounds<Pixels>>) -> Point<Pixels> {
    bounds.map_or(Point::default(), |b| {
        b.bottom_left() + point(px(KEY_MENU_IN), Pixels::ZERO)
    })
}

/// Opens the person menu of `key`'s tile on the call's stage from the keyboard, under the tile.
pub fn open_from_key(w: WindowId, key: TileKey, cx: &mut App) {
    let Some((at, Some(channel))) = ui_of(w, cx).map(|u| {
        (
            under(u.menu.bounds.borrow().get(&key).copied()),
            u.state.voice.call.channel,
        )
    }) else {
        return;
    };
    open(w, key, at, (channel, Origin::Stage), cx);
}

/// Opens the person menu of `key`'s person row under `channel`'s row from the keyboard, under the row.
pub fn open_from_row_key(w: WindowId, key: TileKey, channel: ChannelId, cx: &mut App) {
    let Some(at) = ui_of(w, cx).map(|u| {
        under(
            u.menu
                .row_bounds
                .borrow()
                .get(&(channel, key.user))
                .copied(),
        )
    }) else {
        return;
    };
    open(w, key, at, (channel, Origin::Sidebar), cx);
}

/// The focus of `user`'s person row under `channel`'s row, made on first use.
pub(super) fn row_focus_of(
    w: WindowId,
    channel: ChannelId,
    user: UserId,
    cx: &mut App,
) -> Option<FocusHandle> {
    if let Some(h) = ui_of(w, cx)?.menu.rows.get(&(channel, user)) {
        return Some(h.clone());
    }
    let handle = cx.focus_handle();
    ui_mut(w, cx)
        .menu
        .rows
        .insert((channel, user), handle.clone());
    Some(handle)
}

/// Lets go of the row focus of `channel`'s people no longer listed under its row (an away person's row is none), and of
/// every row of a channel that is gone or of another server (the list draws one server at a time). A sidebar menu whose
/// row went with it closes.
pub(super) fn keep_rows(
    w: WindowId,
    channel: &Channel,
    listed: &[UserId],
    state: &AppState,
    cx: &mut App,
) {
    if ui_of(w, cx).is_none() {
        return;
    }
    let keep = |(c, u): &RowKey| {
        if *c == channel.id {
            listed.contains(u)
        } else {
            state
                .channel(*c)
                .is_some_and(|other| other.community_id == channel.community_id)
        }
    };
    let menu = &mut ui_mut(w, cx).menu;
    menu.rows.retain(|k, _| keep(k));
    menu.row_bounds.borrow_mut().retain(|k, _| keep(k));
    if menu.open.as_ref().is_some_and(|o| {
        o.origin == Origin::Sidebar && !menu.rows.contains_key(&(o.channel, o.key.user))
    }) {
        menu.open = None;
    }
}

/// The focus of every person row drawn under `channel`'s row.
pub(super) fn rows_of(w: WindowId, channel: ChannelId, cx: &App) -> Vec<FocusHandle> {
    ui_of(w, cx).map_or_else(Vec::new, |u| {
        u.menu
            .rows
            .iter()
            .filter(|((c, _), _)| *c == channel)
            .map(|(_, h)| h.clone())
            .collect()
    })
}

/// The focus of `user`'s person row under `channel`'s row in the sidebar; `None` for a row that is no keyboard stop (an
/// away person's) or not drawn.
pub fn row_focus(w: WindowId, channel: ChannelId, user: UserId, cx: &App) -> Option<FocusHandle> {
    ui_of(w, cx)?.menu.rows.get(&(channel, user)).cloned()
}

/// Whether `w`'s person menu is open (tests).
pub fn is_open(w: WindowId, cx: &App) -> bool {
    ui_of(w, cx).is_some_and(|u| u.menu.open.is_some())
}

/// A person's volume (call/volume.ts: 100 when absent or not a volume), their voice's or their stream's.
pub fn volume_of(values: &VoiceValues, user: UserId, stream: bool) -> u32 {
    let map = if stream {
        &values.stream_volumes
    } else {
        &values.volumes
    };
    map.get(&user.hex())
        .copied()
        .filter(|v| dilla_client::features::voice_prefs::volume::is_volume(*v))
        .unwrap_or(100)
}

/// Sets `user`'s volume (or their stream's) in this device's voice settings; the call applies it.
pub fn set_volume(w: WindowId, user: UserId, stream: bool, percent: u32, cx: &mut App) {
    let Some(client) = client_of(w, cx) else {
        return;
    };
    let user = user.hex();
    let setting = if stream {
        Setting::StreamVolume { user, percent }
    } else {
        Setting::UserVolume { user, percent }
    };
    if let Err(e) = client.voice_prefs().set(setting) {
        log::warn!("voice: the volume was not saved ({})", e.code());
    }
    cx.refresh_windows();
}

/// Mute for me: the volume to 0, or back to what it was before (100 when unknown).
pub fn toggle_mute_for_me(w: WindowId, user: UserId, stream: bool, cx: &mut App) {
    let Some(client) = client_of(w, cx) else {
        return;
    };
    let level = volume_of(&client.voice_prefs().values(), user, stream);
    let next = if level == 0 {
        ui_mut(w, cx)
            .menu
            .before_mute
            .remove(&(stream, user))
            .unwrap_or(100)
    } else {
        ui_mut(w, cx).menu.before_mute.insert((stream, user), level);
        0
    };
    set_volume(w, user, stream, next, cx);
}

/// The server's other voice channels a move can go to (Shell.tsx `rooms`): not `exclude`, not the AFK channel, each with
/// how many people are in it.
pub fn rooms(state: &AppState, channel: &Channel) -> Vec<(ChannelId, String, usize)> {
    rooms_where(state, channel, false)
}

/// [`rooms`], with the community's AFK channel too when `with_afk`: a moderator may move someone there (R26; the instance
/// marks them away).
pub fn rooms_where(
    state: &AppState,
    channel: &Channel,
    with_afk: bool,
) -> Vec<(ChannelId, String, usize)> {
    let afk = state
        .ring
        .afk
        .get(&channel.community_id)
        .and_then(|s| s.channel);
    state
        .channels
        .iter()
        .filter(|c| {
            c.community_id == channel.community_id
                && c.kind == 1
                && c.id != channel.id
                && (with_afk || Some(c.id) != afk)
        })
        .map(|c| (c.id, c.name.clone(), super::count(state, c.id)))
        .collect()
}

/// Closes the person menu that a tile or a sidebar row opened, and the card a tile's Profile opened.
pub fn close(w: WindowId, cx: &mut App) {
    if ui_of(w, cx).is_some() {
        let menu = &mut ui_mut(w, cx).menu;
        menu.open = None;
        menu.card = None;
    }
}

/// The person menu, while one opened from `origin` is open on `channel`: each surface draws only its own, so there is
/// one popup.
pub fn person_menu(
    w: WindowId,
    channel: &Channel,
    origin: Origin,
    cx: &mut App,
) -> Option<AnyElement> {
    let ui = ui_of(w, cx)?;
    let open = ui.menu.open.clone()?;
    if open.origin != origin || open.channel != channel.id {
        return None;
    }
    let key = open.key;
    let mut there = ui.state.voice.participants(channel.id).iter();
    if !there.any(|p| p.device_id == key.device) {
        // It does not come back with them.
        ui_mut(w, cx).menu.open = None;
        return None;
    }
    let (back, drawn_by) = if origin == Origin::Stage {
        (ui.focus_of(&key), "voice-person-menu-stage")
    } else {
        let row = ui.menu.rows.get(&(channel.id, key.user));
        (row.cloned(), "voice-person-menu-sidebar")
    };
    let ctx = super::stage_ctx(ui, channel);
    let at = PersonAt {
        user: key.user,
        from: origin,
        in_call: Some((channel.id, key.device)),
        screen: key.screen,
    };
    let popup = popup(w, &ctx, channel.community_id, at, (open.at, back), cx)?;
    Some(
        div()
            .debug_selector(move || drawn_by.into())
            .child(popup)
            .into_any_element(),
    )
}

/// The menu about `at.user` at `place`, wherever it was opened. When it closes the keyboard goes `back`.
pub fn popup(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    at: PersonAt,
    (place, back): (Point<Pixels>, Option<FocusHandle>),
    cx: &mut App,
) -> Option<AnyElement> {
    let state = &ctx.state;
    let own = super::own_switches(w, state, cx);
    let items = person_menu::items(ctx, community, &at, own)?;
    let card = crate::screens::members::card_of(state, community, at.user);
    let name = card
        .as_ref()
        .map_or_else(|| name_of(state, None, at.user), |c| c.name.clone());
    let title = if state.account.user_id == Some(at.user) {
        tf("callStage.tile.you", &[("name", &name)])
    } else {
        name.clone()
    };
    let username = card.as_ref().map(|c| format!("@{}", c.username));
    let room = at.in_call.and_then(|(id, _)| {
        let dm = || (state.dms.get(id)).map(|d| crate::screens::dms::names::dm_title(state, d));
        state.channel(id).map(|c| c.name.clone()).or_else(dm)
    });
    let room = room.map(|room| tf("callStage.menu.where", &[("room", &room)]));
    let sub: Vec<_> = username
        .filter(|u| u != "@")
        .into_iter()
        .chain(room)
        .collect();
    let bot = card.is_some_and(|c| c.is_bot);
    let picture = person_picture(w, at.user, bot, FetchPriority::Call, cx);
    let mut who = div().flex().flex_col().min_w_0().child(
        line(
            title.clone(),
            text::SM,
            line_height(text::SM, 1.3),
            color::FG,
        )
        .weight(font::WEIGHT_DISPLAY)
        .ellipsis(),
    );
    if !sub.is_empty() {
        let height = line_height(text::META, 1.3);
        who = who.child(line(sub.join(" · "), text::META, height, color::FG_3).ellipsis());
    }
    let mut head = div().flex().flex_col().child(
        div()
            .flex()
            .items_center()
            .gap(px(m::HEAD_GAP))
            .px(px(m::HEAD_PAD))
            .pt(px(m::HEAD_PAD))
            .pb(px(m::HEAD_PAD_B))
            .mb(px(m::HEAD_MB))
            .border_b_1()
            .border_color(color::HAIRLINE)
            .child(
                Avatar::new("person-menu-avatar", name)
                    .size(AvatarSize::Member)
                    .picture(picture)
                    .shape(if bot {
                        AvatarShape::Bot
                    } else {
                        AvatarShape::Circle
                    }),
            )
            .child(who),
    );
    let volume_focus = at.has_volume(state).then(|| volume_focus(w, cx));
    if let Some(focus) = &volume_focus {
        let values = ctx.client.as_ref().map(|c| c.voice_prefs().values());
        let level = person_menu::level(values.as_ref(), &at);
        head = head.child(volume(w, &at, level, focus));
    }
    let ctx = ctx.clone();
    let menu = ActionMenu::new(
        "person-menu",
        tf("members.menu.label", &[("name", &title)]),
        items,
    )
    .no_trigger(back.as_ref())
    .open(true)
    .at(place)
    .priority(layer::MENU)
    .width(px(m::WIDTH))
    .head(head)
    .head_stop(volume_focus.as_ref())
    .on_open_change(move |open, _w, cx| {
        if !open {
            if ui_of(w, cx).is_some() {
                ui_mut(w, cx).menu.open = None;
            }
            crate::screens::members::close_menu(w, cx);
            cx.refresh_windows();
        }
    })
    .on_select(move |id, window, cx| {
        if id != "profile" {
            person_menu::choose(w, &ctx, community, &at, id, window, cx);
        } else if let (Origin::Stage, Some((_, device))) = (at.from, at.in_call) {
            // Under the tile.
            close(w, cx);
            ui_mut(w, cx).menu.card = Some(TileKey {
                user: at.user,
                device,
                screen: false,
            });
        } else {
            let from = (place, back.clone());
            crate::screens::members::open_profile(w, &ctx, community, &at, from, window, cx);
        }
    });
    Some(menu.into_any_element())
}

fn volume_focus(w: WindowId, cx: &mut App) -> FocusHandle {
    if let Some(focus) = ui_of(w, cx).and_then(|u| u.menu.volume.clone()) {
        return focus;
    }
    let focus = cx.focus_handle();
    ui_mut(w, cx).menu.volume = Some(focus.clone());
    focus
}

/// The volume of `at.user`, or of their share, under the menu's head.
fn volume(w: WindowId, at: &PersonAt, level: u32, focus: &FocusHandle) -> gpui::Div {
    let (user, stream) = (at.user, at.screen);
    let label = t(if stream {
        "callStage.menu.streamVolume"
    } else {
        "callStage.menu.volume"
    });
    let value = tf("callStage.menu.value", &[("n", &level.to_string())]);
    // The web portals this menu to `<body>` (CallTile.tsx:248, VoiceChannelRow.tsx:104), outside `.d-root`: its text
    // never takes the root's `--line-height`, so it stays put at every density (Task 19b).
    let height = line_height(text::XS, 1.5);
    div()
        .flex()
        .flex_col()
        .gap(px(m::VOLUME_GAP))
        .px(px(m::VOLUME_PAD_X))
        .pt(px(m::VOLUME_PAD_T))
        .pb(px(m::VOLUME_PAD_B))
        .child(
            div()
                .flex()
                .justify_between()
                .child(line(label, text::XS, height, color::FG_2))
                .child(line(value, text::XS, height, color::FG)),
        )
        .child(
            div()
                .flex()
                .debug_selector(|| "voice-person-menu-volume".into())
                .child(
                    Slider::new("voice-person-menu-volume", level as i32, 0, 200)
                        .label(label.to_owned())
                        .focus_handle(focus)
                        .in_a_menu()
                        .step(1)
                        .page(10)
                        .on_change(move |v, _commit, _window, cx| {
                            set_volume(w, user, stream, v.clamp(0, 200) as u32, cx);
                        }),
                ),
        )
}

/// Move to (Shell.tsx `onMove`): joins `channel`'s call (which moves this device there), opens it, and says so.
pub fn move_to(w: WindowId, channel: ChannelId, room: &str, cx: &mut App) {
    super::join(channel, w, cx);
    super::open_voice(w, channel, cx);
    dilla_desktop_ui::components::toast::show_toast_in(
        Some(w),
        tf("callStage.menu.moved", &[("room", room)]),
        cx,
    );
}

/// The caption's volume chip (CallTile.tsx `d-call-tile__chip`): "{n} %" on another person's tile while it is not 100.
pub fn volume_chip(level: u32) -> AnyElement {
    div()
        .flex_none()
        .px(px(m::CHIP_PAD_X))
        .rounded(dilla_desktop_ui::tokens::radius::MD)
        .bg(color::SURFACE_HI)
        .child(line(
            t("voice.volumeValue").replace("{n}", &level.to_string()),
            text::MICRO,
            line_height(text::MICRO, 1.5),
            color::FG_2,
        ))
        .into_any_element()
}

/// GAP of ProfileCard.tsx: the card 8px under its tile (above it when there is no room below), 8px from the window's
/// edges.
const CARD_GAP: f32 = 8.0;

/// The profile card the person menu's Profile opened (Shell.tsx `onProfile`: the card anchored to the tile,
/// `placement="below"`): under the tile at its left edge, above it when there is no room below, inside the window. A
/// press outside it or Escape closes it.
pub fn profile_card(
    w: WindowId,
    channel: &Channel,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let ui = ui_of(w, cx)?;
    let key = ui.menu.card.clone()?;
    let tile = ui.menu.bounds.borrow().get(&key).copied();
    let ctx = super::stage_ctx(ui, channel);
    let Some(tile) = tile else {
        ui_mut(w, cx).menu.card = None;
        return None;
    };
    let (community, user) = (channel.community_id, key.user);
    let card = crate::screens::members::profile_card(w, &ctx, community, user, cx)?;
    let viewport = window.viewport_size();
    let gap = px(CARD_GAP);
    let card_w = dilla_desktop_ui::components::members::space::CARD_OUTER_W;
    let x = tile.origin.x.min(viewport.width - card_w - gap).max(gap);
    // Below the tile; `anchored` keeps it inside the window when there is no room under it.
    let below = point(x, tile.bottom() + gap);
    let close = move |cx: &mut App| {
        if ui_of(w, cx).is_some() {
            ui_mut(w, cx).menu.card = None;
        }
        cx.refresh_windows();
    };
    Some(
        deferred(
            anchored()
                .position(below)
                .snap_to_window_with_margin(gap)
                .child(
                    div()
                        .id("voice-profile-card")
                        .debug_selector(|| "voice-profile-card".into())
                        .occlude()
                        .on_mouse_down_out(move |_, _, cx| close(cx))
                        .on_key_down(move |e: &gpui::KeyDownEvent, _, cx| {
                            if e.keystroke.key == "escape" {
                                cx.stop_propagation();
                                close(cx);
                            }
                        })
                        .child(card)
                        .child(dilla_desktop_ui::ledge::occluder(layer::PROFILE_CARD)),
                ),
        )
        .with_priority(layer::PROFILE_CARD)
        .into_any_element(),
    )
}
