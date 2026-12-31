//! The soundboard's picker (interface spec, The button, The picker, A sound tile, Accessibility; Jonas's tile menu and
//! remove dialog, plan Task 10).
//!
//! - **The button** is the voice panel's third action ([`button_info`]): pressed while the picker is open, disabled while
//!   deafened, drawn only in community calls.
//! - **The picker** ([`overlay`]) hangs 8px above the panel and 8px in from the sidebar's left edge: search (focused when it
//!   opens), favourites (hidden when there are none), the server's sounds by name, the press notice and the footer (the
//!   soundboard slider, then "Add sound" for holders of Manage sounds, disabled with the cap line at 48 sounds). With no
//!   sounds it is the empty card, whose first line is the "arriving" line while the catalog is incomplete.
//! - **The grid** is one Tab stop: the arrows move (two to a row), Enter or Space plays (a held key's repeat does not),
//!   `f` stars, F2 edits, the menu key or Shift+F10 opens the tile menu. A press plays, a second press on the playing tile stops,
//!   pressing another replaces it; the picker stays open.
//! - **The tile menu** (right-click, the menu key, Shift+F10): "Favourite"/"Unfavourite" (F), "Preview", and for the
//!   sound's uploader and holders of Manage sounds "Edit sound" (F2, [`super::edit`]), then a divider and "Remove sound" in
//!   `--danger`.
//! - **The remove dialog**: "Remove {name}?", "It is removed for everyone in {server}. This can't be undone.", Cancel and
//!   a danger "Remove sound". A playing copy of the sound stops at once; a failure keeps the dialog with its error line.
//!
//! Escape or a press outside closes the picker, and focus goes back to the button.

use std::time::Instant;

use dilla_client::features::soundboard::{AssetId, NOTICE_FOR, RemoveError, name_key};
use dilla_client::state::soundboard::{PlayNotice, SoundEntry};
use dilla_client::state::{AppState, CommunityId};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::toast::{show_error_toast_in, show_toast_in};
use dilla_desktop_ui::components::tooltip::{SHOW_DELAY, tooltip};
use dilla_desktop_ui::components::voice_settings::slider::Slider;
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::metrics::{OPACITY_DISABLED, focus_ring, shadow_2};
use dilla_desktop_ui::roving::opens_context_menu;
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, font, motion, radius, text};
use gpui::{
    AnyElement, App, AppContext, Bounds, FocusHandle, Focusable, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled, Window,
    WindowId, anchored, canvas, deferred, div, point, px, relative,
};
use gpui_component::input::{Input, InputEvent, InputState};

use super::fields::icon_of;
use super::{CAP, m, shown_name, ui_mut, ui_of};
use crate::strings::{t, tf};

/// The tile menu, while open.
#[derive(Clone, Debug, PartialEq)]
pub struct TileMenu {
    pub asset: AssetId,
    pub index: usize,
    pub at: Point<Pixels>,
    pub keyboard: bool,
}

/// The remove dialog, while open.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoveDialog {
    pub community: CommunityId,
    pub asset: AssetId,
    pub name: String,
    pub busy: bool,
    pub error: Option<String>,
    /// Which dialog this is ([`super::next_number`]).
    nr: u64,
}

/// The menu's item ids (the items' debug selectors are `menu-item-<id>`).
pub const MENU_FAVOURITE: &str = "soundboard-menu-favourite";
pub const MENU_PREVIEW: &str = "soundboard-menu-preview";
pub const MENU_EDIT: &str = "soundboard-menu-edit";
pub const MENU_REMOVE: &str = "soundboard-menu-remove";

/// One tile the picker shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub entry: SoundEntry,
    /// It is in the favourites section (a favourite is also in the server's section).
    pub favourite_section: bool,
}

/// What the picker shows for a state and a search.
#[derive(Clone, Debug, PartialEq)]
pub struct PickerView {
    pub community: CommunityId,
    pub server: String,
    /// The favourites (filtered), then every sound (filtered, by name).
    pub tiles: Vec<Tile>,
    pub favourites: usize,
    pub can_play: bool,
    pub can_manage: bool,
    pub at_cap: bool,
    /// The catalog has no entry.
    pub empty: bool,
    /// Sounds are on their way: references live while the catalog is incomplete.
    pub arriving: bool,
    /// The sound this device plays, and how far it has played (0 to 1).
    pub playing: Option<(AssetId, f32)>,
    pub notice: Option<&'static str>,
    pub volume: u8,
}

impl PickerView {
    /// The picker of `state`'s call, searched for `query`, at `now`.
    pub fn of(state: &AppState, query: &str, now: Instant) -> Option<Self> {
        let community = super::call_community(state)?;
        let server = state
            .communities
            .iter()
            .find(|c| c.id == community)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let catalog = state.soundboard.catalogs.get(&community);
        let entries: Vec<SoundEntry> = catalog.map(|c| c.entries.clone()).unwrap_or_default();
        let live = catalog.map_or(0, |c| c.live_refs);
        let complete = catalog.is_some_and(|c| c.complete);
        let q = name_key(query);
        let shown = |e: &SoundEntry| q.is_empty() || name_key(&shown_name(e)).contains(&q);
        let mut all: Vec<SoundEntry> = entries.iter().filter(|e| shown(e)).cloned().collect();
        all.sort_by(|a, b| {
            name_key(&a.name)
                .cmp(&name_key(&b.name))
                .then(a.suffix.cmp(&b.suffix))
        });
        let favs: Vec<SoundEntry> = all.iter().filter(|e| e.favourite).cloned().collect();
        let favourites = favs.len();
        let tiles = favs
            .into_iter()
            .map(|entry| Tile {
                entry,
                favourite_section: true,
            })
            .chain(all.into_iter().map(|entry| Tile {
                entry,
                favourite_section: false,
            }))
            .collect();
        let playing = state
            .account
            .user_id
            .and_then(|u| state.soundboard.playing.get(&u))
            .map(|p| {
                let gone = now.saturating_duration_since(p.started).as_secs_f32();
                let len = p.duration.as_secs_f32();
                (
                    p.asset,
                    if len > 0.0 {
                        (gone / len).clamp(0.0, 1.0)
                    } else {
                        1.0
                    },
                )
            });
        let notice = state
            .soundboard
            .notice
            .filter(|(_, at)| now.saturating_duration_since(*at) < NOTICE_FOR)
            .map(|(n, _)| match n {
                PlayNotice::Cooldown => t("soundboard.cooldown"),
                PlayNotice::Forbidden => t("soundboard.forbidden"),
            });
        Some(Self {
            community,
            server,
            tiles,
            favourites,
            can_play: super::can_play(state),
            can_manage: super::can_manage(state, community),
            at_cap: live >= CAP,
            empty: entries.is_empty(),
            arriving: live > 0 && !complete,
            playing,
            notice,
            volume: state.soundboard.volume,
        })
    }
}

/// The grid's next tile for `key` from `i`, over a favourites section of `favs` tiles then a server section of `all`,
/// two to a row ([`m::COLUMNS`]): Left and Right step through both, Up and Down keep the column across rows and
/// sections, Home and End jump. No wrapping. `None`: the key is not the grid's.
pub fn grid_next(key: &str, i: usize, favs: usize, all: usize) -> Option<usize> {
    let n = favs + all;
    if n == 0 {
        return None;
    }
    let cols = m::COLUMNS;
    // Each section's (first index, length).
    let sections: Vec<(usize, usize)> = [(0, favs), (favs, all)]
        .into_iter()
        .filter(|(_, len)| *len > 0)
        .collect();
    let at = sections
        .iter()
        .position(|(first, len)| i >= *first && i < first + len)
        .unwrap_or(0);
    let (first, len) = sections[at];
    let pos = i - first;
    let (row, col) = (pos / cols, pos % cols);
    let rows = len.div_ceil(cols);
    Some(match key {
        "right" => (i + 1).min(n - 1),
        "left" => i.saturating_sub(1),
        "home" => 0,
        "end" => n - 1,
        "down" => {
            if row + 1 < rows {
                first + ((row + 1) * cols + col).min(len - 1)
            } else if let Some((f2, l2)) = sections.get(at + 1) {
                f2 + col.min(l2 - 1)
            } else {
                i
            }
        }
        "up" => {
            if row > 0 {
                first + (row - 1) * cols + col
            } else if at > 0 {
                let (f0, l0) = sections[at - 1];
                let last_row = (l0 - 1) / cols;
                f0 + (last_row * cols + col).min(l0 - 1)
            } else {
                i
            }
        }
        _ => return None,
    })
}

// ---- the button ----------------------------------------------------------------------------------------------------

/// What the panel's soundboard button draws.
pub struct ButtonInfo {
    pub open: bool,
    pub disabled: bool,
    pub focus: FocusHandle,
    pub bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
}

/// The soundboard button of `window`'s panel, in a community call only (no DM or group DM).
pub fn button_info(w: WindowId, state: &AppState, cx: &mut App) -> Option<ButtonInfo> {
    super::call_community(state)?;
    let disabled = super::deafened(state);
    if ui_of(w, cx).is_none_or(|u| u.button_focus.is_none()) {
        let handle = cx.focus_handle().tab_stop(true);
        ui_mut(w, cx).button_focus = Some(handle);
    }
    let ui = ui_of(w, cx)?;
    Some(ButtonInfo {
        open: ui.open,
        disabled,
        focus: ui.button_focus.clone()?,
        bounds: ui.button_bounds.clone(),
    })
}

/// The button's press: opens the picker with the search focused, or closes it.
pub fn toggle(w: WindowId, window: &mut Window, cx: &mut App) {
    let Some(state) = crate::screens::voice::ui_of(w, cx).map(|u| u.state.clone()) else {
        return;
    };
    if super::deafened(&state) || super::call_community(&state).is_none() {
        return;
    }
    if ui_of(w, cx).is_some_and(|u| u.open) {
        close(w, window, cx);
    } else {
        open(w, window, cx);
    }
}

fn ensure_focus(w: WindowId, window: &mut Window, cx: &mut App) {
    if ui_of(w, cx).is_some_and(|u| u.search.is_some() && u.grid_focus.is_some()) {
        return;
    }
    let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("soundboard.search")));
    let events = cx.subscribe(&search, move |input, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            let value = input.read(cx).value().to_string();
            let ui = ui_mut(w, cx);
            ui.held = None;
            ui.query = value;
            ui.selected = 0;
            ui.hovered = None;
            cx.refresh_windows();
        }
    });
    let grid = cx.focus_handle().tab_stop(true);
    let ui = ui_mut(w, cx);
    ui.search = Some(search);
    ui._search_events = Some(events);
    ui.grid_focus = Some(grid);
}

/// Opens the picker; focus goes to the search field (to the picker itself when it shows the empty card).
pub fn open(w: WindowId, window: &mut Window, cx: &mut App) {
    // One of three at a time (connection statistics spec): the statistics and "Your share" close, and the focus they held
    // does not go back to their buttons.
    crate::screens::voice::stats::close_quiet(w, cx);
    crate::screens::voice::close_your_share_quiet(w, cx);
    ensure_focus(w, window, cx);
    let ui = ui_mut(w, cx);
    ui.open = true;
    ui.held = None;
    ui.selected = 0;
    ui.hovered = None;
    ui.query.clear();
    let search = ui.search.clone();
    let grid = ui.grid_focus.clone();
    if let Some(search) = &search {
        search.update(cx, |s, cx| s.set_value("", window, cx));
    }
    let empty = crate::screens::voice::ui_of(w, cx)
        .and_then(|u| PickerView::of(&u.state, "", Instant::now()))
        .is_none_or(|v| v.empty);
    let target = if empty {
        grid
    } else {
        search.map(|s| s.read(cx).focus_handle(cx)).or(grid)
    };
    if let Some(target) = target {
        window.defer(cx, move |window, cx| target.focus(window, cx));
    }
    window.refresh();
}

/// Closes the picker (and its menu) without moving the focus (the statistics or "Your share" are opening and take it).
pub fn close_quiet(w: WindowId, cx: &mut App) {
    if ui_of(w, cx).is_none_or(|u| !u.open) {
        return;
    }
    ui_mut(w, cx).shut();
    cx.refresh_windows();
}

/// Closes the picker (and its menu); focus goes back to the button.
pub fn close(w: WindowId, window: &mut Window, cx: &mut App) {
    let ui = ui_mut(w, cx);
    ui.shut();
    let back = ui.button_focus.clone();
    if let Some(back) = back {
        window.defer(cx, move |window, cx| back.focus(window, cx));
    }
    window.refresh();
}

// ---- pressing ------------------------------------------------------------------------------------------------------

/// A press on tile `asset`: plays it, or stops it when it is this device's playing sound. Nothing on a disabled tile.
fn press(w: WindowId, asset: AssetId, cx: &mut App) {
    let Some(state) = crate::screens::voice::ui_of(w, cx).map(|u| u.state.clone()) else {
        return;
    };
    let Some(view) = PickerView::of(&state, "", Instant::now()) else {
        return;
    };
    let Some(tile) = view.tiles.iter().find(|t| t.entry.asset == asset) else {
        return;
    };
    if !view.can_play || tile.entry.bad {
        return;
    }
    if view.playing.is_some_and(|(a, _)| a == asset) {
        super::stop(w, cx);
    } else {
        super::play(w, asset, cx);
    }
    cx.refresh_windows();
}

fn toggle_favourite(w: WindowId, asset: AssetId, cx: &mut App) {
    let Some(state) = crate::screens::voice::ui_of(w, cx).map(|u| u.state.clone()) else {
        return;
    };
    let Some(community) = super::call_community(&state) else {
        return;
    };
    let on = !state
        .soundboard
        .catalogs
        .get(&community)
        .and_then(|c| c.entries.iter().find(|e| e.asset == asset))
        .is_some_and(|e| e.favourite);
    super::set_favourite(w, community, asset, on, cx);
    cx.refresh_windows();
}

pub(super) fn open_menu(w: WindowId, index: usize, at: Option<Point<Pixels>>, cx: &mut App) {
    let Some(state) = crate::screens::voice::ui_of(w, cx).map(|u| u.state.clone()) else {
        return;
    };
    let query = ui_of(w, cx).map(|u| u.query.clone()).unwrap_or_default();
    let Some(view) = PickerView::of(&state, &query, Instant::now()) else {
        return;
    };
    let Some(tile) = view.tiles.get(index) else {
        return;
    };
    let keyboard = at.is_none();
    let at = at.unwrap_or_else(|| {
        ui_of(w, cx)
            .and_then(|u| u.tile_bounds.borrow().get(&index).copied())
            .map_or(Point::default(), |b| b.bottom_left())
    });
    let ui = ui_mut(w, cx);
    ui.held = None;
    ui.selected = index;
    ui.menu = Some(TileMenu {
        asset: tile.entry.asset,
        index,
        at,
        keyboard,
    });
    cx.refresh_windows();
}

fn on_grid_key(w: WindowId, e: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App) {
    let k = &e.keystroke;
    let Some(state) = crate::screens::voice::ui_of(w, cx).map(|u| u.state.clone()) else {
        return;
    };
    let Some(ui) = ui_of(w, cx) else {
        return;
    };
    let Some(view) = PickerView::of(&state, &ui.query, Instant::now()) else {
        return;
    };
    let n = view.tiles.len();
    if n == 0 {
        return;
    }
    let i = ui.selected.min(n - 1);
    if opens_context_menu(k) {
        cx.stop_propagation();
        open_menu(w, i, None, cx);
        return;
    }
    if k.modifiers.modified() {
        return;
    }
    match k.key.as_str() {
        "enter" | "space" => {
            cx.stop_propagation();
            // A held key's repeat is not another press (Review Focus 4).
            if !e.is_held {
                press(w, view.tiles[i].entry.asset, cx);
            }
        }
        "f" => {
            cx.stop_propagation();
            if !e.is_held {
                toggle_favourite(w, view.tiles[i].entry.asset, cx);
            }
        }
        "f2" => {
            cx.stop_propagation();
            if !e.is_held {
                super::edit::open(w, view.community, view.tiles[i].entry.asset, window, cx);
            }
        }
        key => {
            if let Some(next) = grid_next(key, i, view.favourites, n - view.favourites) {
                cx.stop_propagation();
                let ui = ui_mut(w, cx);
                ui.held = None;
                ui.selected = next;
                window.refresh();
            }
        }
    }
}

// ---- drawing -------------------------------------------------------------------------------------------------------

fn micro_label(text_: String) -> impl IntoElement {
    line(text_.to_uppercase(), text::MICRO, m::LABEL_LH, color::FG_2)
        .weight(font::WEIGHT_LABEL)
        .tracking(m::LABEL_TRACKING)
}

/// Tile `index`.
#[allow(clippy::too_many_arguments)]
fn tile(
    w: WindowId,
    index: usize,
    t_: &Tile,
    view: &PickerView,
    selected: bool,
    flash: bool,
    reduced: bool,
    cx: &App,
) -> AnyElement {
    let e = &t_.entry;
    let asset = e.asset;
    let name = shown_name(e);
    let playing = view.playing.filter(|(a, _)| *a == asset);
    let disabled = !view.can_play || e.bad;
    let selector = format!("soundboard-tile-{index}");
    let label = if playing.is_some() {
        tf("soundboard.stop", &[("name", &name)])
    } else {
        tf("soundboard.play", &[("name", &name)])
    };
    let (bg, fg, glyph) = if playing.is_some() {
        (color::ACCENT_SOFT, color::ACCENT_2, color::ACCENT)
    } else if selected {
        (color::HOVER_ACTION, color::FG, color::FG_2)
    } else {
        (color::SURFACE_HI, color::FG_BODY, color::FG_2)
    };
    let lh = root_line_height(text::XS);
    let mut el = div()
        .id(("soundboard-tile", index))
        .debug_selector(move || selector.clone())
        .a11y(Role::Button, label)
        .relative()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(m::TILE_INNER_GAP))
        .h(px(m::TILE_H))
        .px(px(m::TILE_PAD_X))
        .min_w_0()
        .rounded(radius::MD)
        .border_1()
        .border_color(if playing.is_some() {
            color::ACCENT
        } else if selected {
            color::ACCENT_RING
        } else {
            gpui::transparent_black()
        });
    if flash {
        el = dilla_desktop_ui::motion::flash(el, ("soundboard-flash", index), cx);
        if !reduced {
            el = el.bg(bg);
        }
    } else {
        el = el.bg(bg);
    }
    if !disabled && playing.is_none() && !selected {
        el = el.hover(|s| s.bg(color::HOVER_ACTION));
    }
    if disabled {
        el = el
            .opacity(OPACITY_DISABLED)
            .node_props(|n| n.set_disabled())
            .tooltip(tooltip(
                if view.can_play {
                    t("soundboard.unavailable")
                } else {
                    t("soundboard.denied")
                },
                &[],
            ))
            .tooltip_show_delay(SHOW_DELAY);
    } else {
        el = el.cursor_pointer();
    }
    el = el
        .on_click(move |_, _, cx| press(w, asset, cx))
        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
            cx.stop_propagation();
            open_menu(w, index, Some(ev.position), cx);
        })
        .child(
            Icon::new(icon_of(&e.icon))
                .size(px(m::TILE_GLYPH))
                .color(glyph),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(line(name.clone(), text::XS, lh, fg).ellipsis()),
        );
    // Favourites carry the `--warn` star after the name (soundboard.html). On hover or keyboard selection the star toggle
    // and the preview control take its place in the row, so the name, which shrinks (`min_w_0`), ends in an ellipsis
    // before them: laid over the row they drew on top of a long name's last letters (alpha.38).
    let star_on = e.favourite;
    let hovered = ui_of(w, cx).and_then(|u| u.hovered) == Some(index);
    if selected || hovered {
        el = el.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .child(
                    div()
                        .id(("soundboard-tile-star", index))
                        .a11y(Role::Button, t("soundboard.star"))
                        .toggled(star_on)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(m::TILE_CONTROL))
                        .rounded(radius::SM)
                        .cursor_pointer()
                        .hover(|s| s.bg(color::SURFACE_HI))
                        .child(
                            Icon::new(IconName::Star)
                                .size(px(m::TILE_CONTROL_GLYPH))
                                .color(if star_on { color::WARN } else { color::FG_2 }),
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            toggle_favourite(w, asset, cx);
                        }),
                )
                .child(
                    div()
                        .id(("soundboard-tile-preview", index))
                        .a11y(Role::Button, t("soundboard.preview"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(m::TILE_CONTROL))
                        .rounded(radius::SM)
                        .cursor_pointer()
                        .hover(|s| s.bg(color::SURFACE_HI))
                        .child(
                            Icon::new(IconName::Volume2)
                                .size(px(m::TILE_CONTROL_GLYPH))
                                .color(color::FG_2),
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            super::preview_sound(w, asset, cx);
                        }),
                ),
        );
    } else if star_on {
        el = el.child(
            div().flex_none().child(
                Icon::new(IconName::Star)
                    .size(px(m::TILE_STAR))
                    .color(color::WARN),
            ),
        );
    }
    el = el.on_hover(move |on, window, cx| {
        let ui = ui_mut(w, cx);
        let was = ui.hovered;
        if *on {
            ui.hovered = Some(index);
        } else if was == Some(index) {
            ui.hovered = None;
        }
        if ui.hovered != was {
            window.refresh();
        }
    });
    // The playing sound's progress line; with reduced motion the fill and border alone show it.
    if let Some((_, f)) = playing
        && !reduced
    {
        el = el.child(
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .h(px(m::PROGRESS_H))
                .w(relative(f))
                .bg(color::ACCENT),
        );
    }
    el.into_any_element()
}

fn grid_rows(
    w: WindowId,
    range: std::ops::Range<usize>,
    view: &PickerView,
    selected: Option<usize>,
    flash: Option<AssetId>,
    reduced: bool,
    cx: &App,
) -> impl IntoElement {
    let bounds = ui_of(w, cx).map(|u| u.tile_bounds.clone());
    div()
        .grid()
        .grid_cols(m::COLUMNS as u16)
        .gap(px(m::TILE_GAP))
        .children(range.map(|i| {
            let t_ = &view.tiles[i];
            let flashing = flash == Some(t_.entry.asset) && !t_.favourite_section;
            let b = bounds.clone();
            div()
                .relative()
                .min_w_0()
                .child(tile(
                    w,
                    i,
                    t_,
                    view,
                    selected == Some(i),
                    flashing,
                    reduced,
                    cx,
                ))
                .child(
                    canvas(
                        move |bb, _, _| {
                            if let Some(b) = &b {
                                b.borrow_mut().insert(i, bb);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
        }))
}

fn add_button(w: WindowId, community: CommunityId, disabled: bool, primary: bool) -> AnyElement {
    let lh = root_line_height(text::XS);
    let (bg, fg, edge) = if primary {
        (color::ACCENT, color::ACCENT_INK, color::ACCENT)
    } else {
        (
            gpui::transparent_black(),
            color::FG_BODY,
            color::CONTROL_EDGE_FIELD,
        )
    };
    let mut b = div()
        .id("soundboard-add")
        .debug_selector(|| "soundboard-add".to_owned())
        .a11y(Role::Button, t("soundboard.add"))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(m::ADD_GAP))
        .h(px(m::ADD_H))
        .px(px(m::ADD_PAD_X))
        .bg(bg)
        .border_1()
        .border_color(edge)
        .rounded(radius::MD)
        .child(Icon::new(IconName::Plus).size(px(m::ADD_GLYPH)).color(fg))
        .child(line(t("soundboard.add"), text::XS, lh, fg));
    if disabled {
        b = b.opacity(OPACITY_DISABLED).node_props(|n| n.set_disabled());
    } else {
        b = b
            .tab_index(0)
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .hover(move |s| {
                if primary {
                    s.bg(color::ACCENT_2)
                } else {
                    s.bg(color::HOVER_ACTION)
                }
            })
            .on_click(move |_, window, cx| super::add::open(w, community, window, cx));
    }
    b.into_any_element()
}

fn empty_card(w: WindowId, view: &PickerView) -> AnyElement {
    let first = if view.arriving {
        div()
            .id("soundboard-arriving")
            .debug_selector(|| "soundboard-arriving".to_owned())
            .a11y(Role::Status, t("soundboard.arriving"))
            .child(line(
                t("soundboard.arriving"),
                text::UI,
                root_line_height(text::UI),
                color::FG,
            ))
    } else {
        div()
            .id("soundboard-empty")
            .debug_selector(|| "soundboard-empty".to_owned())
            .a11y(Role::Heading, t("soundboard.empty"))
            .child(
                line(
                    t("soundboard.empty"),
                    text::MD,
                    root_line_height(text::MD),
                    color::FG,
                )
                .weight(font::WEIGHT_LABEL),
            )
    };
    let mut card = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(m::EMPTY_GAP))
        .p(px(m::EMPTY_PAD))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(m::EMPTY_TILE))
                .rounded(radius::LG)
                .bg(color::SURFACE_HI)
                .child(
                    Icon::new(IconName::LayoutGrid)
                        .size(px(m::EMPTY_GLYPH))
                        .color(color::FG_2),
                ),
        )
        .child(first)
        .child(
            // `paragraph` returns one element per wrapped line: stack them (a row would set them side by side, one
            // overlong line without the spaces the wrap took) and centre each, as the design's `text-align: center`.
            div()
                .flex()
                .flex_col()
                .items_center()
                .children(dilla_desktop_ui::text::paragraph(
                    t("soundboard.emptyBody"),
                    text::UI,
                    root_line_height(text::UI),
                    color::FG_2,
                    m::PICKER_W - 2.0 * (m::PICKER_PAD + m::EMPTY_PAD),
                )),
        );
    if view.can_manage {
        card = card.child(add_button(w, view.community, view.at_cap, true));
    }
    card.into_any_element()
}

fn footer(w: WindowId, view: &PickerView) -> AnyElement {
    let lh = root_line_height(text::META);
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(m::FOOT_GAP))
        .child(
            Icon::new(IconName::Volume2)
                .size(px(m::FOOT_GLYPH))
                .color(color::FG_2),
        )
        .child(
            div()
                .debug_selector(|| "soundboard-volume".to_owned())
                .flex_1()
                .min_w_0()
                .child(
                    Slider::new("soundboard-volume", i32::from(view.volume), 0, 100)
                        .label(t("soundboard.volume"))
                        .on_change(move |v, commit, _, cx| {
                            if commit {
                                super::set_volume(w, v.clamp(0, 100) as u8, cx);
                            }
                        }),
                ),
        )
        .child(div().w(px(m::PERCENT_W)).flex().justify_end().child(line(
            format!("{}%", view.volume),
            text::META,
            lh,
            color::FG_2,
        )));
    if view.can_manage {
        row = row.child(add_button(w, view.community, view.at_cap, false));
    }
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(m::FOOT_GAP))
        .pt(px(m::FOOT_PAD_T))
        .border_t_1()
        .border_color(color::HAIRLINE)
        .child(row);
    if view.can_manage && view.at_cap {
        col = col.child(
            div()
                .id("soundboard-add-cap")
                .debug_selector(|| "soundboard-add-cap".to_owned())
                .a11y(Role::Status, t("soundboard.add.cap"))
                .flex()
                .justify_end()
                .child(line(t("soundboard.add.cap"), text::META, lh, color::FG_3)),
        );
    }
    col.into_any_element()
}

/// The picker panel.
fn picker(w: WindowId, view: &PickerView, window: &mut Window, cx: &mut App) -> AnyElement {
    let reduced = cx.reduce_motion();
    let now = Instant::now();
    let Some(ui) = ui_of(w, cx) else {
        return div().into_any_element();
    };
    let flash = ui
        .flash
        .filter(|(_, at)| now.saturating_duration_since(*at) < motion::FLASH)
        .map(|(a, _)| a);
    let grid_focus = ui.grid_focus.clone();
    let search = ui.search.clone();
    let grid_focused = grid_focus.as_ref().is_some_and(|f| f.is_focused(window));
    let n = view.tiles.len();
    let selected = (n > 0).then(|| ui.selected.min(n - 1));
    let bounds = ui.button_bounds.clone();
    if ui.focus_picker {
        // Opened again after an add: the focus goes where a press would put it, so Escape closes the picker.
        let target = if view.empty {
            grid_focus.clone()
        } else {
            search
                .as_ref()
                .map(|s| s.read(cx).focus_handle(cx))
                .or_else(|| grid_focus.clone())
        };
        ui_mut(w, cx).focus_picker = false;
        if let Some(target) = target {
            window.defer(cx, move |window, cx| target.focus(window, cx));
        }
    }
    let mut panel = div()
        .id("soundboard-picker")
        .debug_selector(|| "soundboard-picker".to_owned())
        .modal_dialog(t("soundboard.name"))
        .occlude()
        .flex()
        .flex_col()
        .gap(px(m::PICKER_GAP))
        .w(px(m::PICKER_W))
        .p(px(m::PICKER_PAD))
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::CARD_EDGE)
        .rounded(radius::XL)
        .shadow(shadow_2())
        .on_key_down(move |e, window, cx| {
            if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                cx.stop_propagation();
                close(w, window, cx);
            }
        })
        .on_mouse_down_out(move |e, window, cx| {
            let elsewhere = ui_of(w, cx).is_some_and(|u| {
                u.menu.is_some() || u.remove.is_some() || u.add.is_some() || u.edit.is_some()
            });
            let on_button = bounds.get().is_some_and(|b| b.contains(&e.position));
            if !elsewhere && !on_button {
                close(w, window, cx);
            }
        });
    if view.empty {
        // The empty card has no search field: the picker itself holds the focus, so Escape still closes it.
        if let Some(focus) = &grid_focus {
            panel = panel.track_focus(focus);
        }
        panel = panel.child(empty_card(w, view));
        return dilla_desktop_ui::motion::modal_in_unless(
            panel,
            "soundboard-picker-in",
            motion::POPOVER,
            reduced,
            cx,
        );
    }
    if let Some(search) = &search {
        let focused = search
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        panel = panel.child(
            div()
                .id("soundboard-search")
                .debug_selector(|| "soundboard-search".to_owned())
                .flex()
                .items_center()
                .gap(px(m::SEARCH_GAP))
                .h(px(m::SEARCH_H))
                .px(px(m::SEARCH_PAD_X))
                .bg(color::BG_2)
                .border_1()
                .border_color(if focused {
                    color::ACCENT
                } else {
                    color::CONTROL_EDGE_FIELD
                })
                .rounded(radius::MD)
                .text_size(text::BTN)
                .font_family(font::MONO)
                .text_color(color::FG)
                .child(
                    Icon::new(IconName::Search)
                        .size(px(m::SEARCH_GLYPH))
                        .color(color::FG_2),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(search).appearance(false)),
                ),
        );
    }
    let shown_selected = selected.filter(|_| grid_focused);
    let mut list = div()
        .id("soundboard-grid")
        .debug_selector(|| "soundboard-grid".to_owned())
        .a11y(Role::Grid, t("soundboard.name"))
        .flex()
        .flex_col()
        .gap(px(m::PICKER_GAP))
        .max_h(px(
            m::LIST_ROWS * (m::TILE_H + m::TILE_GAP) + 2.0 * (m::LABEL_LH + m::SECTION_GAP)
        ))
        .overflow_y_scroll()
        .on_key_down(move |e, window, cx| on_grid_key(w, e, window, cx));
    if let Some(focus) = &grid_focus {
        list = list.track_focus(focus);
    }
    if view.favourites > 0 {
        list = list.child(
            div()
                .debug_selector(|| "soundboard-favourites".to_owned())
                .flex()
                .flex_col()
                .gap(px(m::SECTION_GAP))
                .child(micro_label(t("soundboard.favourites").to_owned()))
                .child(grid_rows(
                    w,
                    0..view.favourites,
                    view,
                    shown_selected,
                    flash,
                    reduced,
                    cx,
                )),
        );
    }
    list = list.child(
        div()
            .debug_selector(|| "soundboard-sounds".to_owned())
            .flex()
            .flex_col()
            .gap(px(m::SECTION_GAP))
            .child(micro_label(view.server.clone()))
            .child(grid_rows(
                w,
                view.favourites..n,
                view,
                shown_selected,
                flash,
                reduced,
                cx,
            )),
    );
    panel = panel.child(list);
    if let Some(words) = view.notice {
        panel = panel.child(
            div()
                .id("soundboard-notice")
                .debug_selector(|| "soundboard-notice".to_owned())
                .a11y(Role::Status, words)
                .live(Live::Polite)
                .child(line(
                    words,
                    text::UI,
                    root_line_height(text::UI),
                    color::WARN,
                )),
        );
    }
    panel = panel.child(footer(w, view));
    // The progress line moves while this device's sound plays; the flash runs its course.
    if !reduced && (view.playing.is_some() || flash.is_some()) {
        window.request_animation_frame();
    }
    dilla_desktop_ui::motion::modal_in_unless(
        panel,
        "soundboard-picker-in",
        motion::POPOVER,
        reduced,
        cx,
    )
}

/// The tile menu, while open.
fn tile_menu(w: WindowId, state: &AppState, view: &PickerView, cx: &App) -> Option<AnyElement> {
    let ui = ui_of(w, cx)?;
    let menu = ui.menu.clone()?;
    let e = view
        .tiles
        .iter()
        .find(|t| t.entry.asset == menu.asset)?
        .entry
        .clone();
    let mut items = vec![
        MenuItem::new(
            MENU_FAVOURITE,
            if e.favourite {
                t("soundboard.menu.unfavourite")
            } else {
                t("soundboard.menu.favourite")
            },
        )
        .icon(IconName::Star)
        .hint("F"),
        MenuItem::new(MENU_PREVIEW, t("soundboard.menu.preview")).icon(IconName::Play),
    ];
    if super::can_edit(state, view.community, &e) {
        items.push(
            MenuItem::new(MENU_EDIT, t("soundboard.menu.edit"))
                .icon(IconName::Pencil)
                .hint("F2"),
        );
    }
    if super::can_change(state, view.community, &e) {
        items.push(
            MenuItem::new(MENU_REMOVE, t("soundboard.menu.remove"))
                .icon(IconName::Trash2)
                .danger()
                .sep(),
        );
    }
    let back = ui.grid_focus.clone();
    let (community, asset, name) = (view.community, e.asset, shown_name(&e));
    let label = tf("soundboard.menu.label", &[("name", &name)]);
    Some(
        ActionMenu::new("soundboard-tile-menu", label, items)
            .open(true)
            .width(px(m::MENU_W))
            .at(menu.at)
            .no_trigger(back.as_ref())
            .priority(6)
            .on_select(move |id, window, cx| {
                ui_mut(w, cx).menu = None;
                if let Some(back) = &back {
                    window.focus(back, cx);
                }
                match id {
                    MENU_FAVOURITE => toggle_favourite(w, asset, cx),
                    MENU_PREVIEW => super::preview_sound(w, asset, cx),
                    MENU_EDIT => super::edit::open(w, community, asset, window, cx),
                    MENU_REMOVE => {
                        ui_mut(w, cx).remove = Some(RemoveDialog {
                            community,
                            asset,
                            name: name.clone(),
                            busy: false,
                            error: None,
                            nr: super::next_number(),
                        });
                    }
                    _ => {}
                }
                cx.refresh_windows();
            })
            .on_open_change(move |open, _, cx| {
                if !open {
                    ui_mut(w, cx).menu = None;
                    cx.refresh_windows();
                }
            })
            .into_any_element(),
    )
}

/// Confirms the removal: the client removes the sound. Success closes the dialog and toasts "Removed {name}"; the
/// client stops a playing copy of it on this device then, this device's own play included (`Soundboard::remove`, whose
/// own stop ends the local feeder through `SoundEvent::OwnStop`). A failure keeps the dialog with its error line and
/// stops nothing. When that dialog closed since (its call ended), the answer is a toast, and a newer one is not touched.
fn confirm_remove(w: WindowId, cx: &mut App) {
    let Some(d) = ui_of(w, cx).and_then(|u| u.remove.clone()) else {
        return;
    };
    if d.busy {
        return;
    }
    if let Some(r) = ui_mut(w, cx).remove.as_mut() {
        r.busy = true;
        r.error = None;
    }
    cx.refresh_windows();
    let owner = super::owner_of(w, cx);
    let answer = super::remove_sound(w, d.community, d.asset, cx);
    let name = d.name.clone();
    cx.spawn(async move |cx| {
        let result = answer.await;
        cx.update(|cx| {
            // The window is another account's now, or nobody's.
            if owner.is_none() || super::owner_of(w, cx) != owner {
                return;
            }
            let dialog = &mut ui_mut(w, cx).remove;
            let asked = dialog.as_mut().filter(|r| r.nr == d.nr);
            match (result, asked) {
                (Ok(()), asked) => {
                    if asked.is_some() {
                        *dialog = None;
                    }
                    show_toast_in(
                        Some(w),
                        tf("soundboard.remove.removed", &[("name", &name)]),
                        cx,
                    );
                }
                (Err(e), Some(r)) => {
                    r.busy = false;
                    r.error = Some(remove_error_text(e));
                }
                (Err(e), None) => show_error_toast_in(Some(w), remove_error_text(e), cx),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// The words of a failed removal: a refused one (403) has its own line (Task 10 M1), anything else the generic one.
pub fn remove_error_text(e: RemoveError) -> String {
    match e {
        RemoveError::Forbidden => t("soundboard.remove.forbidden").to_owned(),
        RemoveError::Other => t("privateResult.failed").to_owned(),
    }
}

fn remove_dialog(w: WindowId, server: &str, cx: &App) -> Option<AnyElement> {
    let d = ui_of(w, cx)?.remove.clone()?;
    Some(
        ConfirmDialog::new(
            "soundboard-remove-dialog",
            tf("soundboard.remove.title", &[("name", &d.name)]),
            tf("soundboard.remove.body", &[("server", server)]),
            t("soundboard.remove.confirm"),
            t("soundboard.remove.confirm"),
            t("soundboard.remove.cancel"),
        )
        .tone(Tone::Danger)
        .busy(d.busy)
        .error(d.error.clone().map(Into::into))
        .can_close(!d.busy)
        .confirm_wrap(|el| {
            div()
                .debug_selector(|| "soundboard-remove-confirm".to_owned())
                .child(el)
                .into_any_element()
        })
        .on_confirm(move |_, cx| confirm_remove(w, cx))
        .on_close(move |_, cx| {
            if ui_of(w, cx)
                .and_then(|u| u.remove.as_ref())
                .is_some_and(|r| !r.busy)
            {
                ui_mut(w, cx).remove = None;
                cx.refresh_windows();
            }
        })
        .into_any_element(),
    )
}

/// Wakes the window when the press notice's 3 s are up, so it goes without another event.
fn wake_for_notice(w: WindowId, state: &AppState, cx: &mut App) {
    let Some((_, at)) = state.soundboard.notice else {
        return;
    };
    if ui_of(w, cx).and_then(|u| u.notice_wake) == Some(at) {
        return;
    }
    ui_mut(w, cx).notice_wake = Some(at);
    let left = NOTICE_FOR.saturating_sub(at.elapsed());
    let timer = cx.background_executor().timer(left);
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// What the soundboard draws over `window`'s panel: the picker (hidden while the add dialog is open), its tile menu and
/// the remove dialog. Drawn from the panel's dock, so the picker hangs from the panel's top-left corner. The add and the
/// edit dialog are the window's ([`super::dialogs`]).
pub fn overlay(
    w: WindowId,
    state: &AppState,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    // Out of a community call the picker is closed (`super::follow_call`); deafened, it does not stay open either.
    if super::deafened(state) && ui_of(w, cx).is_some_and(|u| u.open) {
        ui_mut(w, cx).shut();
    }
    wake_for_notice(w, state, cx);
    super::edit::settle(w, state, window, cx);
    let query = ui_of(w, cx).map(|u| u.query.clone()).unwrap_or_default();
    let Some(view) = PickerView::of(state, &query, Instant::now()) else {
        return out;
    };
    let (open, adding) = ui_of(w, cx).map_or((false, false), |u| (u.open, u.add.is_some()));
    if open && !adding {
        let panel = picker(w, &view, window, cx);
        out.push(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(
                    deferred(
                        anchored()
                            .anchor(gpui::Anchor::BottomLeft)
                            .offset(point(px(m::PICKER_INSET), -px(m::PICKER_INSET)))
                            // Seasonal effects: the picker is over the snow, at its deferred priority.
                            .child(
                                div()
                                    .relative()
                                    .child(panel)
                                    .child(dilla_desktop_ui::ledge::occluder(3)),
                            ),
                    )
                    .with_priority(3),
                )
                .into_any_element(),
        );
        if let Some(menu) = tile_menu(w, state, &view, cx) {
            out.push(menu);
        }
    }
    if let Some(d) = remove_dialog(w, &view.server, cx) {
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_keeps_the_column_across_rows_and_sections() {
        // Two favourites (one row), then seven sounds (rows of two, two, two, one).
        assert_eq!(grid_next("down", 0, 2, 7), Some(2));
        assert_eq!(grid_next("down", 1, 2, 7), Some(3));
        assert_eq!(grid_next("down", 3, 2, 7), Some(5));
        assert_eq!(grid_next("down", 7, 2, 7), Some(8), "to the short last row");
        assert_eq!(grid_next("down", 8, 2, 7), Some(8));
        assert_eq!(grid_next("up", 4, 2, 7), Some(2));
        assert_eq!(grid_next("up", 2, 2, 7), Some(0));
        assert_eq!(grid_next("up", 3, 2, 7), Some(1), "up into the favourites");
        assert_eq!(grid_next("right", 8, 2, 7), Some(8));
        assert_eq!(grid_next("left", 0, 2, 7), Some(0));
        assert_eq!(grid_next("end", 0, 2, 7), Some(8));
        assert_eq!(grid_next("x", 0, 2, 7), None);
        assert_eq!(grid_next("down", 0, 0, 0), None);
    }
}
