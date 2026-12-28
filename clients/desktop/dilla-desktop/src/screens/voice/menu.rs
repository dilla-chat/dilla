//! The stage's person menu (VoiceView.tsx `personMenu`, packages/ui PersonContextMenu, Signal §5.4): a right-click on a
//! tile, or Shift+F10 / the Menu key on the selected one, opens it at the pointer (under the tile for a key).
//!
//! - Another person: their volume ("User volume", a shared screen's "Stream volume", 0-200 % in steps of 1, which the
//!   call applies to what it plays, `session::gains`), Profile and Message (on a person tile), Mute for me (the volume at 0,
//!   and back to what it was) and Copy username ("@{name} copied").
//! - Yourself: Mute and Deafen with their shortcuts, Profile, Move to the server's other voice channels (with how many are
//!   in each; the AFK channel is not offered) and Leave voice. A move joins that room and says "You moved to {room}".
//!
//! Edit roles (Manage roles) and Mention (only with an open composer, which the stage has none of) are not offered here.
//!
//! Live bug T12 (Jonas, 2026-12-04): the sidebar's person rows under a voice row open the same menu
//! (VoiceChannelRow.tsx:75-105: a right-click, the Menu key or Shift+F10), with no stage open. The surface that opened it
//! draws it ([`Origin`]), so a stage and a sidebar of the same channel never draw two. The sidebar's menu leaves Profile
//! out: its card is placed by a stage tile.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::features::voice_prefs::values::{Setting, VoiceValues};
use dilla_client::state::{AppState, Channel, ChannelId, UserId};
use gpui::{
    AnyElement, App, Bounds, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels,
    Point, Styled, Window, WindowId, anchored, deferred, div, point, px,
};

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::components::voice_settings::Slider;
use dilla_desktop_ui::components::{Avatar, AvatarShape, AvatarSize};
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, font, text};

use super::{TileKey, client_of, is_bot, keycaps, name_of, ui_mut, ui_of};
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

/// The id prefix of a Move to room.
const MOVE: &str = "move:";

/// The id prefix of a moderator's move of another person to a room (Task 14).
const MOD_MOVE: &str = "mod-move:";

/// The surface a person menu was opened from, which alone draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A stage tile (the full-screen one included).
    Stage,
    /// A person row under a voice row in the sidebar.
    Sidebar,
}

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

/// The moderator's items on `user`'s person tile, appended to `items`: Server mute or its undo and Server deafen or its undo
/// (`mute_members` and rank), then Move to each of the community's other voice channels and Disconnect (`move_members` and
/// rank). Each permission is read as the instance decides it. `mute_members` is the server-wide permission, which a
/// channel the viewer can see takes away while the person sits in it and it denies the viewer (`holds_mute_over`); a
/// channel's allow gives nothing. `move_members` is the viewer's resolved bit in `channel` and, for a Move, in the room it
/// goes to (`holds_move_in`), so a room that denies the viewer is not offered. Returns the rooms a Move can go to, for
/// [`choose`]: none for a managed Bot (R21), whom the instance refuses to move (409 `E_BOT_NOT_MOVABLE`). Nothing in a
/// call that has no community (a DM call has no roles).
pub fn moderation_items(
    state: &AppState,
    channel: &Channel,
    user: UserId,
    bot: bool,
    items: &mut Vec<MenuItem>,
) -> Vec<(ChannelId, String, usize)> {
    use dilla_client::features::members::{
        MenuAction, holds_move_in, holds_mute_over, may_move, voice_actions,
    };
    let community = channel.community_id;
    let (Some(me), Some(owner)) = (
        state.account.user_id,
        state
            .communities
            .iter()
            .find(|c| c.id == community)
            .map(|c| c.owner),
    ) else {
        return Vec::new();
    };
    let Some(member) = state
        .members
        .get(&community)
        .and_then(|m| m.iter().find(|m| m.user_id == user))
    else {
        return Vec::new();
    };
    let access = state.roles.access.get(&community);
    let roles = state.roles.roles_of(community);
    let bits = dilla_client::features::voice_moderation::moderated(state, community, user);
    let mut first = true;
    let mut sep = |item: MenuItem| {
        if std::mem::take(&mut first) {
            item.sep()
        } else {
            item
        }
    };
    let mute = holds_mute_over(state, community, user);
    for a in voice_actions(member, access, me, owner, roles, bits, mute) {
        let (id, label, icon) = match a {
            MenuAction::ServerMute => ("server-mute", "voiceMod.mute", IconName::MicOff),
            MenuAction::ServerUnmute => ("server-unmute", "voiceMod.unmute", IconName::Mic),
            MenuAction::ServerDeafen => {
                ("server-deafen", "voiceMod.deafen", IconName::HeadphoneOff)
            }
            MenuAction::ServerUndeafen => {
                ("server-undeafen", "voiceMod.undeafen", IconName::Headphones)
            }
            _ => continue,
        };
        items.push(sep(MenuItem::new(id, t(label)).icon(icon)));
    }
    let mut move_rooms = Vec::new();
    if may_move(
        member,
        access,
        me,
        owner,
        roles,
        holds_move_in(state, channel.id),
    ) {
        if !bot {
            move_rooms = rooms_where(state, channel, true);
            move_rooms.retain(|(room, ..)| holds_move_in(state, *room));
            for (i, (id, room, n)) in move_rooms.iter().enumerate() {
                let mut item = MenuItem::new(
                    format!("{MOD_MOVE}{}", id.hex()),
                    tf("voiceMod.move", &[("room", room)]),
                )
                .icon(IconName::Volume2)
                .room()
                .hint(n.to_string());
                if i == 0 {
                    item = sep(item).heading(t("callStage.menu.moveTo"));
                }
                items.push(item);
            }
        }
        items.push(sep(MenuItem::new("disconnect", t("voiceMod.disconnect"))
            .icon(IconName::PhoneOff)
            .danger()));
    }
    move_rooms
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
    let (key, at) = (open.key, open.at);
    let state = ui.state.clone();
    let return_focus = match origin {
        Origin::Stage => ui.stage_focus.clone(),
        Origin::Sidebar => ui.menu.rows.get(&(channel.id, key.user)).cloned(),
    };
    // Profile's card is placed by a stage tile: the sidebar's menu leaves it out.
    let profile = origin == Origin::Stage;
    let p = state
        .voice
        .participants(channel.id)
        .iter()
        .find(|p| p.device_id == key.device)
        .cloned()?;
    let values = client_of(w, cx).map(|c| c.voice_prefs().values());
    let own = p.own;
    let user = key.user;
    let stream = key.screen;
    let name = name_of(&state, Some(channel), user);
    let bot = is_bot(&state, Some(channel), user);
    let title = if own {
        tf("callStage.tile.you", &[("name", &name)])
    } else {
        name.clone()
    };
    let username = state
        .members
        .get(&channel.community_id)
        .and_then(|m| m.iter().find(|m| m.user_id == user))
        .map(|m| m.username.clone())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| name.clone());
    let level = values.as_ref().map_or(100, |v| volume_of(v, user, stream));
    let tunable = !own;
    let person = !stream;
    let mut items: Vec<MenuItem> = Vec::new();
    let mut move_rooms = Vec::new();
    if own {
        let (mute_keys, deafen_keys) = keycaps();
        // Named by what the press does: a deafened microphone is muted, and its press unmutes.
        let drawn = super::own_switches(w, &state, cx);
        let (muted, deafened) = (drawn.muted, drawn.deafened);
        items.push(
            MenuItem::new(
                "mute",
                t(if muted {
                    "callStage.bar.unmute"
                } else {
                    "callStage.bar.mute"
                }),
            )
            .icon(if muted {
                IconName::Mic
            } else {
                IconName::MicOff
            })
            .hint(mute_keys),
        );
        items.push(
            MenuItem::new(
                "deafen",
                t(if deafened {
                    "callStage.bar.undeafen"
                } else {
                    "callStage.bar.deafen"
                }),
            )
            .icon(if deafened {
                IconName::Headphones
            } else {
                IconName::HeadphoneOff
            })
            .hint(deafen_keys),
        );
        if profile {
            items.push(MenuItem::new("profile", t("members.menu.profile")).icon(IconName::User));
        }
        move_rooms = rooms(&state, channel);
        for (i, (id, room, n)) in move_rooms.iter().enumerate() {
            let mut item = MenuItem::new(format!("{MOVE}{}", id.hex()), room.clone())
                .icon(IconName::Volume2)
                .room()
                .hint(n.to_string());
            if i == 0 {
                item = item.sep().heading(t("callStage.menu.moveTo"));
            }
            items.push(item);
        }
        let mut leave = MenuItem::new("leave", t("callStage.menu.leave"))
            .icon(IconName::PhoneOff)
            .danger();
        if move_rooms.is_empty() {
            leave = leave.sep();
        }
        items.push(leave);
    } else {
        if person {
            if profile {
                items
                    .push(MenuItem::new("profile", t("members.menu.profile")).icon(IconName::User));
            }
            items.push(
                MenuItem::new("message", t("members.menu.message")).icon(IconName::MessageSquare),
            );
        }
        if tunable {
            items.push(
                MenuItem::new("mute-for-me", t("callStage.menu.muteForMe"))
                    .icon(IconName::VolumeX)
                    .check(level == 0),
            );
        }
        items.push(MenuItem::new("copy", t("callStage.menu.copy")).icon(IconName::Copy));
        // T15: Block or Unblock on a person's tile, never on one's own or a screen's.
        if person && let Some(a) = dilla_client::features::members::block_action(&state, user) {
            let unblock = a == dilla_client::features::members::MenuAction::Unblock;
            items.push(
                MenuItem::new(
                    if unblock { "unblock" } else { "block" },
                    t(if unblock {
                        "block.unblock"
                    } else {
                        "block.block"
                    }),
                )
                .icon(if unblock {
                    IconName::Eye
                } else {
                    IconName::Ban
                }),
            );
        }
        // Task 14: the moderator's actions on another person's tile, with the permission and rank (advisory: the instance
        // decides again). A managed Bot is never movable (R21), but its mute, deafen and disconnect stay offered.
        if person {
            move_rooms = moderation_items(&state, channel, user, bot, &mut items);
        }
    }

    let where_ = tf("callStage.menu.where", &[("room", &channel.name)]);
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
                Avatar::new("voice-person-menu-avatar", name.clone())
                    .size(AvatarSize::Member)
                    .picture(crate::screens::avatars::person_picture(
                        w,
                        user,
                        bot,
                        dilla_client::features::avatars::FetchPriority::Call,
                        cx,
                    ))
                    .shape(if bot {
                        AvatarShape::Bot
                    } else {
                        AvatarShape::Circle
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        line(title, text::SM, line_height(text::SM, 1.3), color::FG)
                            .weight(font::WEIGHT_DISPLAY)
                            .ellipsis(),
                    )
                    .child(line(
                        where_,
                        text::META,
                        line_height(text::META, 1.3),
                        color::FG_3,
                    )),
            ),
    );
    if tunable {
        let label = t(if stream {
            "callStage.menu.streamVolume"
        } else {
            "callStage.menu.volume"
        });
        let value = tf("callStage.menu.value", &[("n", &level.to_string())]);
        let label_for_slider = label.to_owned();
        head = head.child(
            div()
                .flex()
                .flex_col()
                .gap(px(m::VOLUME_GAP))
                .px(px(m::VOLUME_PAD_X))
                .pt(px(m::VOLUME_PAD_T))
                .pb(px(m::VOLUME_PAD_B))
                // The web portals this menu to `<body>` (CallTile.tsx:248, VoiceChannelRow.tsx:104), outside `.d-root`: its
                // text never takes the root's `--line-height`, so it stays put at every density (Task 19b).
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(line(
                            label,
                            text::XS,
                            line_height(text::XS, 1.5),
                            color::FG_2,
                        ))
                        .child(line(value, text::XS, line_height(text::XS, 1.5), color::FG)),
                )
                .child(
                    div()
                        .flex()
                        .debug_selector(|| "voice-person-menu-volume".into())
                        .child(
                            Slider::new("voice-person-menu-volume", level as i32, 0, 200)
                                .label(label_for_slider)
                                .step(1)
                                .page(10)
                                .on_change(move |v, _commit, _window, cx| {
                                    set_volume(w, user, stream, v.clamp(0, 200) as u32, cx);
                                }),
                        ),
                ),
        );
    }
    let prefix = if own { MOVE } else { MOD_MOVE };
    let room_names: HashMap<String, (ChannelId, String)> = move_rooms
        .into_iter()
        .map(|(id, room, _)| (format!("{prefix}{}", id.hex()), (id, room)))
        .collect();
    let (source, community) = (channel.id, channel.community_id);
    let drawn_by = match origin {
        Origin::Stage => "voice-person-menu-stage",
        Origin::Sidebar => "voice-person-menu-sidebar",
    };
    let menu = ActionMenu::new(
        "voice-person-menu",
        tf("callStage.menu.label", &[("name", &name)]),
        items,
    )
    .no_trigger(return_focus.as_ref())
    .open(true)
    .at(at)
    .priority(layer::MENU)
    .width(px(m::WIDTH))
    .head(head)
    .on_open_change(move |open, _w, cx| {
        if !open {
            if ui_of(w, cx).is_some() {
                ui_mut(w, cx).menu.open = None;
            }
            cx.refresh_windows();
        }
    })
    .on_select(move |id, window, cx| {
        choose(
            w,
            id,
            (&key, source, community),
            stream,
            &username,
            &room_names,
            window,
            cx,
        );
    });
    Some(
        div()
            .debug_selector(move || drawn_by.into())
            .child(menu)
            .into_any_element(),
    )
}

#[allow(clippy::too_many_arguments)]
fn choose(
    w: WindowId,
    id: &str,
    (key, source, community): (&TileKey, ChannelId, dilla_client::state::CommunityId),
    stream: bool,
    username: &str,
    rooms: &HashMap<String, (ChannelId, String)>,
    window: &mut Window,
    cx: &mut App,
) {
    let user = key.user;
    let close = |cx: &mut App| {
        if ui_of(w, cx).is_some() {
            ui_mut(w, cx).menu.open = None;
        }
    };
    match id {
        "mute" => {
            close(cx);
            super::toggle_mute_in(w, cx);
        }
        "deafen" => {
            close(cx);
            super::toggle_deafen_in(w, cx);
        }
        "leave" => {
            close(cx);
            super::leave(w, cx);
        }
        "mute-for-me" => toggle_mute_for_me(w, user, stream, cx),
        "block" | "unblock" => {
            close(cx);
            if let Some(ui) = ui_of(w, cx) {
                let state = ui.state.clone();
                let client = ui.client.clone();
                crate::screens::members::set_blocked(
                    client.as_deref(),
                    &state,
                    user,
                    id == "block",
                    window,
                    cx,
                );
            }
        }
        "server-mute" | "server-unmute" | "server-deafen" | "server-undeafen" => {
            close(cx);
            if let Some(ui) = ui_of(w, cx) {
                let state = ui.state.clone();
                let client = ui.client.clone();
                crate::screens::members::set_server_moderation(
                    w,
                    client.as_deref(),
                    &state,
                    community,
                    user,
                    id,
                    cx,
                );
            }
        }
        "disconnect" => {
            close(cx);
            if let Some(client) = client_of(w, cx) {
                crate::screens::messages::actions::report_when_done(
                    w,
                    client.voice_moderation().disconnect(source, user),
                    cx,
                );
            }
        }
        "copy" => {
            close(cx);
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(format!("@{username}")));
            dilla_desktop_ui::components::toast::show_toast_in(
                Some(w),
                tf("callStage.menu.copied", &[("name", username)]),
                cx,
            );
        }
        "profile" => {
            close(cx);
            if ui_of(w, cx).is_some() {
                ui_mut(w, cx).menu.card = Some(key.clone());
            }
        }
        "message" => {
            close(cx);
            message(w, user, window, cx);
        }
        other => {
            close(cx);
            if let Some((channel, room)) = rooms.get(other) {
                if other.starts_with(MOD_MOVE) {
                    if let Some(client) = client_of(w, cx) {
                        crate::screens::messages::actions::report_when_done(
                            w,
                            client
                                .voice_moderation()
                                .move_member(source, user, *channel),
                            cx,
                        );
                    }
                } else {
                    move_to(w, *channel, room, cx);
                }
            }
        }
    }
    cx.refresh_windows();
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

/// Message (Shell.tsx `startDm`): opens (or makes) the DM with `user` and goes there; a DM that could not be opened
/// says so (final review R4e).
fn message(w: WindowId, user: UserId, window: &mut Window, cx: &mut App) {
    let Some(client) = client_of(w, cx) else {
        return;
    };
    crate::screens::members::open_dm(&client, user, window, cx);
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
    // Every action closes this card too (MemberCardHost.tsx `onAction`), Message and Compare included (final review
    // R4a): the member list's own action path closes only the member list's card.
    let card = crate::screens::members::profile_card(w, &ctx, community, user, cx)?.on_action(
        move |id, window, cx| {
            if ui_of(w, cx).is_some() {
                ui_mut(w, cx).menu.card = None;
            }
            crate::screens::members::choose(w, community, user, id, window, cx);
            cx.refresh_windows();
        },
    );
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
